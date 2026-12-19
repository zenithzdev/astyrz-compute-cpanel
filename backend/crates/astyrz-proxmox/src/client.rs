//! Proxmox VE HTTP API client.
//!
//! Auth is an API token (`PVEAPIToken=user@realm!tokenid=secret`) which is the documented,
//! least-privilege mechanism. The secret is decrypted from the database by the API layer and
//! handed here for the lifetime of one request batch; it is never logged (see `Debug`).

use std::time::Duration;

use astyrz_core::power::PowerAction;
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use url::Url;

use crate::error::ProviderError;
use crate::types::*;
use crate::{Hypervisor, TaskHandle, TaskOutcome};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(40);
const MAX_GET_RETRIES: u32 = 2;

pub struct PveClient {
    http: reqwest::Client,
    base: Url,
    token_id: String,
    token_secret: String,
    /// `host:port`, used to build the console WebSocket URL.
    host: String,
}

impl std::fmt::Debug for PveClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PveClient")
            .field("base", &self.base.as_str())
            .field("token_id", &self.token_id)
            .field("token_secret", &"<redacted>")
            .finish()
    }
}

impl PveClient {
    /// `api_url` is the node root, e.g. `https://127.0.0.1:8006`.
    pub fn new(
        api_url: &str,
        token_id: &str,
        token_secret: &str,
        tls_verify: bool,
    ) -> Result<Self, ProviderError> {
        let root = Url::parse(api_url.trim_end_matches('/'))
            .map_err(|e| ProviderError::Decode(format!("invalid API URL: {e}")))?;
        if !matches!(root.scheme(), "http" | "https") {
            return Err(ProviderError::Decode(
                "API URL must be http or https".into(),
            ));
        }
        let host = match (root.host_str(), root.port()) {
            (Some(h), Some(p)) if !h.is_empty() => format!("{h}:{p}"),
            (Some(h), None) if !h.is_empty() => format!("{h}:8006"),
            _ => return Err(ProviderError::Decode("API URL has no host".into())),
        };
        let base = Url::parse(&format!(
            "{}/api2/json/",
            root.as_str().trim_end_matches('/')
        ))
        .map_err(|e| ProviderError::Decode(format!("invalid API URL: {e}")))?;

        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .danger_accept_invalid_certs(!tls_verify)
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent("astyrz-compute/1.0")
            .build()
            .map_err(|e| ProviderError::Transport(e.to_string()))?;

        Ok(Self {
            http,
            base,
            token_id: token_id.to_string(),
            token_secret: token_secret.to_string(),
            host,
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// The `Authorization` value for the console upgrade. Kept explicit so the console proxy
    /// does not have to know how the token header is assembled.
    pub fn auth_header_for_console(&self) -> String {
        self.auth_header()
    }

    fn url(&self, path: &str) -> Result<Url, ProviderError> {
        self.base
            .join(path.trim_start_matches('/'))
            .map_err(|e| ProviderError::Decode(format!("bad path {path}: {e}")))
    }

    fn auth_header(&self) -> String {
        format!("PVEAPIToken={}={}", self.token_id, self.token_secret)
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ProviderError> {
        let url = self.url(path)?;
        let mut last: Option<ProviderError> = None;
        for attempt in 0..=MAX_GET_RETRIES {
            let mut req = self
                .http
                .get(url.clone())
                .header("Authorization", self.auth_header());
            if !query.is_empty() {
                req = req.query(query);
            }
            match req.send().await {
                Ok(resp) => {
                    let envelope: Envelope<T> = self.decode(resp).await?;
                    return Ok(envelope.data);
                }
                Err(e) => {
                    let err = classify_reqwest(e);
                    if err.is_retryable() && attempt < MAX_GET_RETRIES {
                        last = Some(err);
                        tokio::time::sleep(Duration::from_millis(250 * u64::from(attempt + 1)))
                            .await;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
        Err(last.unwrap_or_else(|| ProviderError::Transport("retries exhausted".into())))
    }

    async fn post(&self, path: &str, form: &[(&str, String)]) -> Result<Value, ProviderError> {
        let url = self.url(path)?;
        let req = self
            .http
            .post(url)
            .header("Authorization", self.auth_header())
            .form(form);
        let resp = req.send().await.map_err(classify_reqwest)?;
        let envelope: Envelope<Value> = self.decode(resp).await?;
        Ok(envelope.data)
    }

    async fn delete(&self, path: &str) -> Result<Value, ProviderError> {
        let url = self.url(path)?;
        let resp = self
            .http
            .delete(url)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(classify_reqwest)?;
        let envelope: Envelope<Value> = self.decode(resp).await?;
        Ok(envelope.data)
    }

    async fn decode<T: DeserializeOwned>(
        &self,
        resp: reqwest::Response,
    ) -> Result<Envelope<T>, ProviderError> {
        let status = resp.status();
        let body = resp.text().await.map_err(classify_reqwest)?;
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ProviderError::Unauthorized);
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(ProviderError::NotFound(extract_message(&body)));
        }
        if !status.is_success() {
            return Err(ProviderError::Api {
                status: status.as_u16(),
                message: extract_message(&body),
            });
        }
        serde_json::from_str::<Envelope<T>>(&body).map_err(|e| ProviderError::Decode(e.to_string()))
    }

    /// POST that returns a task UPID (`data` is the UPID string).
    /// PUT with a form body, used by endpoints PVE exposes as PUT (disk resize).
    async fn put_task(
        &self,
        path: &str,
        form: &[(&str, String)],
    ) -> Result<TaskHandle, ProviderError> {
        let url = self.url(path)?;
        let resp = self
            .http
            .put(url)
            .header("Authorization", self.auth_header())
            .form(form)
            .send()
            .await
            .map_err(classify_reqwest)?;
        let envelope: Envelope<Value> = self.decode(resp).await?;
        let upid = envelope
            .data
            .as_str()
            .ok_or_else(|| ProviderError::Decode("expected a task UPID".into()))?
            .to_string();
        Ok(TaskHandle {
            upid,
            node: String::new(),
        })
    }

    /// Destructive calls (guest destroy) are DELETE with query parameters in PVE; the
    /// response body is the task UPID exactly like the POST variants.
    async fn delete_task(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<TaskHandle, ProviderError> {
        let url = self.url(path)?;
        let resp = self
            .http
            .delete(url)
            .query(query)
            .header("Authorization", self.auth_header())
            .send()
            .await
            .map_err(classify_reqwest)?;
        let envelope: Envelope<Value> = self.decode(resp).await?;
        let upid = envelope
            .data
            .as_str()
            .ok_or_else(|| ProviderError::Decode("expected a task UPID".into()))?
            .to_string();
        Ok(TaskHandle {
            upid,
            node: String::new(),
        })
    }

    async fn post_task(
        &self,
        path: &str,
        form: &[(&str, String)],
    ) -> Result<TaskHandle, ProviderError> {
        let data = self.post(path, form).await?;
        let upid = data
            .as_str()
            .ok_or_else(|| ProviderError::Decode("expected a task UPID".into()))?
            .to_string();
        Ok(TaskHandle {
            upid,
            node: String::new(),
        })
    }
}

#[derive(serde::Deserialize)]
struct Envelope<T> {
    data: T,
}

fn classify_reqwest(e: reqwest::Error) -> ProviderError {
    if e.is_timeout() {
        ProviderError::Timeout(REQUEST_TIMEOUT)
    } else if e.is_connect() {
        ProviderError::Transport(format!("connection failed: {e}"))
    } else {
        ProviderError::Transport(e.to_string())
    }
}

/// Proxmox puts the useful text in `message`, `errors` or `data`.
fn extract_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        // Field-level detail is far more actionable than the generic PVE "Parameter
        // verification failed.", so it wins when both are present.
        if let Some(errors) = v.get("errors").and_then(Value::as_object) {
            let joined = errors
                .iter()
                .map(|(k, val)| format!("{k}: {}", val.as_str().unwrap_or("invalid")))
                .collect::<Vec<_>>()
                .join("; ");
            if !joined.is_empty() {
                return joined;
            }
        }
        if let Some(m) = v.get("message").and_then(Value::as_str) {
            return m.to_string();
        }
        if let Some(m) = v.get("data").and_then(Value::as_str) {
            return m.to_string();
        }
    }
    truncate(body, 200)
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let cut: String = s.chars().take(n).collect();
    format!("{cut}…")
}

fn parse_pve_config(value: &Value) -> GuestConfig {
    let get_str = |k: &str| value.get(k).and_then(Value::as_str).map(str::to_string);
    let get_u32 = |k: &str| -> Option<u32> {
        value.get(k).and_then(|v| match v {
            Value::Number(n) => n.as_u64().map(|x| x as u32),
            Value::String(s) => s.parse().ok(),
            _ => None,
        })
    };
    let get_bool = |k: &str| -> Option<bool> {
        value.get(k).and_then(|v| match v {
            Value::Number(n) => Some(n.as_u64().unwrap_or(0) != 0),
            Value::String(s) => Some(s == "1" || s == "on" || s == "true"),
            _ => None,
        })
    };

    let mut disks = Vec::new();
    if let Some(map) = value.as_object() {
        for (k, v) in map {
            let is_disk = k.starts_with("scsi")
                || k.starts_with("virtio")
                || k.starts_with("sata")
                || k.starts_with("ide");
            if is_disk {
                if let Some(s) = v.as_str() {
                    // "local-lvm:vm-102-disk-0,size=50G" -> "50G"
                    let size = s
                        .split(',')
                        .find_map(|p| p.strip_prefix("size="))
                        .unwrap_or("-")
                        .to_string();
                    disks.push((k.clone(), size));
                }
            }
        }
    }

    GuestConfig {
        name: get_str("name"),
        cores: get_u32("cores"),
        sockets: get_u32("sockets"),
        memory: get_u32("memory"),
        balloon: get_u32("balloon"),
        ostype: get_str("ostype"),
        boot: get_str("boot"),
        onboot: get_bool("onboot"),
        agent: get_bool("agent"),
        scsihw: get_str("scsihw"),
        net0: get_str("net0"),
        locks: get_str("lock"),
        disks,
        raw: value.clone(),
    }
}

#[async_trait]
impl Hypervisor for PveClient {
    async fn version(&self) -> Result<VersionInfo, ProviderError> {
        self.get_json("version", &[]).await
    }

    async fn nodes(&self) -> Result<Vec<NodeStatus>, ProviderError> {
        self.get_json("nodes", &[]).await
    }

    async fn node_status(&self, node: &str) -> Result<NodeStatusDetail, ProviderError> {
        self.get_json(&format!("nodes/{node}/status"), &[]).await
    }

    async fn storages(&self, node: &str) -> Result<Vec<StorageInfo>, ProviderError> {
        self.get_json(&format!("nodes/{node}/storage"), &[]).await
    }

    async fn list_guests(&self, node: &str) -> Result<Vec<GuestSummary>, ProviderError> {
        self.get_json(&format!("nodes/{node}/qemu"), &[]).await
    }

    async fn guest_status(&self, node: &str, vmid: u32) -> Result<GuestStatus, ProviderError> {
        self.get_json(&format!("nodes/{node}/qemu/{vmid}/status/current"), &[])
            .await
    }

    async fn guest_config(&self, node: &str, vmid: u32) -> Result<GuestConfig, ProviderError> {
        let v: Value = self
            .get_json(&format!("nodes/{node}/qemu/{vmid}/config"), &[])
            .await?;
        Ok(parse_pve_config(&v))
    }

    async fn power(
        &self,
        node: &str,
        vmid: u32,
        action: PowerAction,
        timeout_secs: Option<u64>,
    ) -> Result<TaskHandle, ProviderError> {
        // Proxmox uses `suspend` for both pause (state in RAM) and suspend-to-disk (`todisk`).
        // Graceful actions are bounded: a guest that ignores ACPI must not keep the customer
        // waiting for the full timeout, so PVE is told to force the transition at the deadline.
        let graceful = |secs: Option<u64>| {
            let mut v = timeout_param(Some(secs.unwrap_or(60).min(120)));
            v.push(("forceStop", "1".to_string()));
            v
        };
        let (endpoint, extra) = match action {
            PowerAction::Start => ("start", Vec::new()),
            PowerAction::Shutdown => ("shutdown", graceful(timeout_secs)),
            PowerAction::Stop => ("stop", Vec::new()),
            PowerAction::Reboot => ("reboot", graceful(timeout_secs)),
            PowerAction::Reset => ("reset", Vec::new()),
            PowerAction::Pause => ("suspend", Vec::new()),
            PowerAction::Suspend => ("suspend", vec![("todisk", "1".to_string())]),
            PowerAction::Resume => ("resume", Vec::new()),
        };
        let mut task = self
            .post_task(
                &format!("nodes/{node}/qemu/{vmid}/status/{endpoint}"),
                &extra,
            )
            .await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn set_resources(
        &self,
        node: &str,
        vmid: u32,
        vcpus: Option<u16>,
        memory_mib: Option<u32>,
    ) -> Result<Option<TaskHandle>, ProviderError> {
        let mut form: Vec<(&str, String)> = Vec::new();
        if let Some(c) = vcpus {
            form.push(("cores", c.to_string()));
        }
        if let Some(m) = memory_mib {
            // PVE rejects non-512-multiples while memory hotplug is on; round up so a
            // resize can never create an unbootable guest.
            let m = if m % 512 == 0 { m } else { m + (512 - m % 512) };
            form.push(("memory", m.to_string()));
            // Keep ballooning intact but never above the sold RAM.
            form.push(("balloon", m.to_string()));
        }
        if form.is_empty() {
            return Ok(None);
        }
        let data = self
            .post(&format!("nodes/{node}/qemu/{vmid}/config"), &form)
            .await?;
        Ok(data.as_str().map(|upid| TaskHandle {
            upid: upid.to_string(),
            node: node.to_string(),
        }))
    }

    async fn resize_disk(
        &self,
        node: &str,
        vmid: u32,
        disk: &str,
        target_gib: u32,
    ) -> Result<TaskHandle, ProviderError> {
        let form = vec![
            ("disk", disk.to_string()),
            ("size", format!("{target_gib}G")),
        ];
        // PVE exposes resize as PUT; POST answers 501 and silently breaks reinstalls.
        let mut task = self
            .put_task(&format!("nodes/{node}/qemu/{vmid}/resize"), &form)
            .await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn snapshot(
        &self,
        node: &str,
        vmid: u32,
        name: &str,
        description: Option<&str>,
    ) -> Result<TaskHandle, ProviderError> {
        let mut form = vec![("snapname", name.to_string())];
        if let Some(d) = description {
            form.push(("description", d.to_string()));
        }
        let mut task = self
            .post_task(&format!("nodes/{node}/qemu/{vmid}/snapshot"), &form)
            .await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn delete_snapshot(
        &self,
        node: &str,
        vmid: u32,
        name: &str,
    ) -> Result<TaskHandle, ProviderError> {
        let data = self
            .delete(&format!("nodes/{node}/qemu/{vmid}/snapshot/{name}"))
            .await?;
        Ok(TaskHandle {
            upid: data.as_str().unwrap_or_default().to_string(),
            node: node.to_string(),
        })
    }

    async fn rollback_snapshot(
        &self,
        node: &str,
        vmid: u32,
        name: &str,
    ) -> Result<TaskHandle, ProviderError> {
        let mut task = self
            .post_task(
                &format!("nodes/{node}/qemu/{vmid}/snapshot/{name}/rollback"),
                &[],
            )
            .await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn list_snapshots(
        &self,
        node: &str,
        vmid: u32,
    ) -> Result<Vec<SnapshotInfo>, ProviderError> {
        let mut list: Vec<SnapshotInfo> = self
            .get_json(&format!("nodes/{node}/qemu/{vmid}/snapshot"), &[])
            .await?;
        for s in &mut list {
            s.is_current = s.name == "current";
        }
        list.retain(|s| !s.is_current);
        Ok(list)
    }

    async fn backup(
        &self,
        node: &str,
        vmid: u32,
        storage: &str,
        mode: &str,
    ) -> Result<TaskHandle, ProviderError> {
        let form = vec![
            ("vmid", vmid.to_string()),
            ("storage", storage.to_string()),
            ("mode", mode.to_string()),
            ("compress", "zstd".to_string()),
        ];
        let mut task = self
            .post_task(&format!("nodes/{node}/vzdump"), &form)
            .await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn list_backup_volumes(
        &self,
        node: &str,
        storage: &str,
    ) -> Result<Vec<BackupVolume>, ProviderError> {
        self.get_json(
            &format!("nodes/{node}/storage/{storage}/content"),
            &[("content", "backup")],
        )
        .await
    }

    async fn restore_backup(
        &self,
        node: &str,
        vmid: u32,
        volid: &str,
        storage: &str,
    ) -> Result<TaskHandle, ProviderError> {
        let form = vec![
            ("archive", volid.to_string()),
            ("vmid", vmid.to_string()),
            ("force", "1".to_string()),
            ("storage", storage.to_string()),
        ];
        let mut task = self.post_task(&format!("nodes/{node}/qemu"), &form).await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn destroy_guest(
        &self,
        node: &str,
        vmid: u32,
        purge: bool,
    ) -> Result<TaskHandle, ProviderError> {
        let mut form = vec![("destroy-unreferenced-disks", "1".to_string())];
        if purge {
            form.push(("purge", "1".to_string()));
        }
        let mut task = self
            .delete_task(&format!("nodes/{node}/qemu/{vmid}"), &form)
            .await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn clone_guest(
        &self,
        node: &str,
        vmid: u32,
        new_vmid: u32,
        name: &str,
        full: bool,
    ) -> Result<TaskHandle, ProviderError> {
        let form = vec![
            ("newid", new_vmid.to_string()),
            ("name", name.to_string()),
            ("full", if full { "1" } else { "0" }.to_string()),
        ];
        let mut task = self
            .post_task(&format!("nodes/{node}/qemu/{vmid}/clone"), &form)
            .await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn migrate_guest(
        &self,
        node: &str,
        vmid: u32,
        target: &str,
        online: bool,
    ) -> Result<TaskHandle, ProviderError> {
        let form = vec![
            ("target", target.to_string()),
            ("online", if online { "1" } else { "0" }.to_string()),
        ];
        let mut task = self
            .post_task(&format!("nodes/{node}/qemu/{vmid}/migrate"), &form)
            .await?;
        task.node = node.to_string();
        Ok(task)
    }

    async fn task_status(&self, node: &str, upid: &str) -> Result<TaskStatus, ProviderError> {
        self.get_json(&format!("nodes/{node}/tasks/{}/status", encode(upid)), &[])
            .await
    }

    async fn task_log(&self, node: &str, upid: &str) -> Result<Vec<String>, ProviderError> {
        let rows: Vec<Value> = self
            .get_json(&format!("nodes/{node}/tasks/{}/log", encode(upid)), &[])
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| r.get("t").and_then(Value::as_str).map(str::to_string))
            .collect())
    }

    async fn wait_for_task(
        &self,
        node: &str,
        upid: &str,
        timeout: Duration,
    ) -> Result<TaskOutcome, ProviderError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Ok(TaskOutcome::TimedOut);
            }
            match self.task_status(node, upid).await {
                Ok(st) => {
                    if st.is_finished() {
                        return Ok(if st.succeeded() {
                            TaskOutcome::Ok
                        } else {
                            TaskOutcome::Failed(
                                st.exitstatus.unwrap_or_else(|| "task failed".into()),
                            )
                        });
                    }
                }
                Err(ProviderError::NotFound(_)) => return Ok(TaskOutcome::Unknown),
                Err(e) if e.is_retryable() => {
                    tracing::debug!(?e, "task poll blip, retrying");
                }
                Err(e) => return Err(e),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn rrd(
        &self,
        node: &str,
        vmid: u32,
        timeframe: &str,
    ) -> Result<Vec<RrdPoint>, ProviderError> {
        self.get_json(
            &format!("nodes/{node}/qemu/{vmid}/rrddata"),
            &[("timeframe", timeframe), ("cf", "AVERAGE")],
        )
        .await
    }

    async fn node_rrd(&self, node: &str, timeframe: &str) -> Result<Vec<RrdPoint>, ProviderError> {
        self.get_json(
            &format!("nodes/{node}/rrddata"),
            &[("timeframe", timeframe), ("cf", "AVERAGE")],
        )
        .await
    }

    async fn vnc_ticket(&self, node: &str, vmid: u32) -> Result<ConsoleTicket, ProviderError> {
        let data = self
            .post(
                &format!("nodes/{node}/qemu/{vmid}/vncproxy"),
                &[("websocket", "1".to_string())],
            )
            .await?;

        let ticket = data
            .get("ticket")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::Decode("vncproxy returned no ticket".into()))?
            .to_string();
        let port = data
            .get("port")
            .and_then(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .ok_or_else(|| ProviderError::Decode("vncproxy returned no port".into()))?;
        let user = data
            .get("user")
            .and_then(Value::as_str)
            .unwrap_or("root@pam")
            .to_string();
        let password = data
            .get("password")
            .and_then(Value::as_str)
            .map(str::to_string);

        let websocket_path = format!(
            "api2/json/nodes/{node}/qemu/{vmid}/vncwebsocket?port={port}&vncticket={}",
            encode(&ticket)
        );

        Ok(ConsoleTicket {
            ticket,
            password,
            port,
            user,
            node: node.to_string(),
            vmid,
            websocket_path,
        })
    }
}

fn timeout_param(t: Option<u64>) -> Vec<(&'static str, String)> {
    match t {
        Some(v) => vec![("timeout", v.to_string())],
        None => Vec::new(),
    }
}

fn encode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Used by the discovery phase: fetch everything about a node in one pass so an import can
/// be done with a handful of round trips instead of one per VM.
impl PveClient {
    pub async fn inventory(&self, node: &str) -> Result<Value, ProviderError> {
        let guests: Vec<GuestSummary> = self.list_guests(node).await?;
        let mut out = Vec::with_capacity(guests.len());
        for g in guests {
            let config = self.guest_config(node, g.vmid).await.ok();
            out.push(json!({
                "vmid": g.vmid,
                "name": g.name,
                "status": g.status,
                "template": g.is_template(),
                "lock": g.lock,
                "maxcpu": g.maxcpu,
                "maxmem": g.maxmem,
                "maxdisk": g.maxdisk,
                "config": config.map(|c| c.raw).unwrap_or(Value::Null),
            }));
        }
        Ok(json!({ "node": node, "guests": out }))
    }

    /// Public connectivity check used by the admin "test node" button.
    pub async fn health(&self) -> Result<(VersionInfo, Vec<NodeStatus>), ProviderError> {
        let v = self.version().await?;
        let n = self.nodes().await?;
        Ok((v, n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_never_prints_the_secret() {
        let c = PveClient::new(
            "https://127.0.0.1:8006",
            "root@pam!convoy",
            "super-secret-token",
            false,
        )
        .unwrap();
        let dbg = format!("{c:?}");
        assert!(dbg.contains("root@pam!convoy"));
        assert!(!dbg.contains("super-secret-token"));
        assert!(dbg.contains("<redacted>"));
    }

    #[test]
    fn base_url_and_host_are_derived() {
        let c = PveClient::new("https://127.0.0.1:8006/", "t", "s", false).unwrap();
        assert_eq!(c.host(), "127.0.0.1:8006");
        assert_eq!(
            c.url("version").unwrap().as_str(),
            "https://127.0.0.1:8006/api2/json/version"
        );
        assert_eq!(
            c.url("nodes/zenith/qemu").unwrap().as_str(),
            "https://127.0.0.1:8006/api2/json/nodes/zenith/qemu"
        );
    }

    #[test]
    fn bad_url_is_rejected() {
        assert!(PveClient::new("not a url", "t", "s", false).is_err());
        assert!(
            PveClient::new("ftp://host:8006", "t", "s", false).is_err(),
            "scheme must be http(s)"
        );
        assert!(PveClient::new("", "t", "s", false).is_err());
    }

    #[test]
    fn auth_header_format() {
        let c = PveClient::new("https://h:8006", "root@pam!astyrz", "abc", false).unwrap();
        assert_eq!(c.auth_header(), "PVEAPIToken=root@pam!astyrz=abc");
    }

    #[test]
    fn config_parsing_reads_the_fields_we_use() {
        let v: Value = serde_json::from_str(
            r#"{
                "name":"riverflow-epyc-64","cores":16,"sockets":1,"memory":64000,
                "balloon":16384,"ostype":"l26","boot":"order=scsi0","onboot":1,
                "agent":"1","scsihw":"virtio-scsi-single",
                "net0":"virtio=BC:24:11:CB:8C:12,bridge=vmbr0",
                "scsi0":"local-lvm:vm-102-disk-0,discard=on,size=50G,ssd=1",
                "ide2":"local-lvm:vm-102-cloudinit,media=cdrom,size=4M"
            }"#,
        )
        .unwrap();
        let c = parse_pve_config(&v);
        assert_eq!(c.name.as_deref(), Some("riverflow-epyc-64"));
        assert_eq!(c.cores, Some(16));
        assert_eq!(c.total_vcpus(), 16);
        assert_eq!(c.memory, Some(64000));
        assert_eq!(c.memory_gib(), 62);
        assert_eq!(c.balloon, Some(16384));
        assert_eq!(c.onboot, Some(true));
        assert_eq!(c.agent, Some(true));
        assert!(c.disks.iter().any(|(k, s)| k == "scsi0" && s == "50G"));
        // cloud-init media is a disk-shaped key; it must not be treated as the root disk.
        assert!(c.disks.iter().any(|(k, _)| k == "ide2"));
    }

    #[test]
    fn config_parsing_survives_odd_values() {
        let v: Value =
            serde_json::from_str(r#"{"memory":"64000","cores":"8","onboot":"1"}"#).unwrap();
        let c = parse_pve_config(&v);
        assert_eq!(c.memory, Some(64000));
        assert_eq!(c.cores, Some(8));
        assert_eq!(c.onboot, Some(true));
    }

    #[test]
    fn error_message_extraction() {
        assert_eq!(
            extract_message(r#"{"message":"VM 999 not running"}"#),
            "VM 999 not running"
        );
        assert_eq!(
            extract_message(r#"{"errors":{"cores":"must be even"}}"#),
            "cores: must be even"
        );
        assert_eq!(extract_message("plain text error"), "plain text error");
    }

    #[test]
    fn query_encoding_is_safe() {
        assert_eq!(
            encode("UPID:zenith:1:2:3:qmstart:100:root@pam:"),
            "UPID%3Azenith%3A1%3A2%3A3%3Aqmstart%3A100%3Aroot%40pam%3A"
        );
        assert!(encode("PVEVC:abc+/=").contains('%'));
    }
}

// ---------------------------------------------------------------- management surface
//
// These calls back the per-server sections (credentials, hostname, DNS, SSH keys, firewall,
// ISOs, rescue). They are thin: every one of them is a real node API call and returns the node's
// own error text, so a failed action can never be reported as a success.

impl PveClient {
    /// Runs a command through the QEMU guest agent. Requires the agent and `qemu-guest-agent`.
    pub async fn agent_exec(
        &self,
        node: &str,
        vmid: u32,
        command: &[&str],
    ) -> Result<Value, ProviderError> {
        // The node API wants `command` repeated once per argument; a single JSON-string form
        // value is accepted by the schema parser but answered with an empty 596 body.
        let form: Vec<(&str, String)> = command
            .iter()
            .map(|part| ("command", (*part).to_string()))
            .collect();
        self.post(&format!("/nodes/{node}/qemu/{vmid}/agent/exec"), &form)
            .await
    }

    /// Polls an exec pid until it exits or the guest agent reports an error.
    pub async fn agent_exec_wait(
        &self,
        node: &str,
        vmid: u32,
        pid: u64,
        timeout: Duration,
    ) -> Result<AgentExecResult, ProviderError> {
        let started = std::time::Instant::now();
        loop {
            let status = self
                .get_json::<Value>(
                    &format!("/nodes/{node}/qemu/{vmid}/agent/exec-status"),
                    &[("pid", &pid.to_string())],
                )
                .await?;
            let exited = status.get("exited").and_then(Value::as_i64).unwrap_or(0) == 1;
            if exited {
                return Ok(AgentExecResult {
                    exit_code: status.get("exitcode").and_then(Value::as_i64).unwrap_or(-1) as i32,
                    out_data: status
                        .get("out-data")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    err_data: status
                        .get("err-data")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                });
            }
            if started.elapsed() > timeout {
                return Err(ProviderError::Api {
                    status: 504,
                    message: "the guest agent did not finish in time".into(),
                });
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    /// Runs a shell command in the guest and waits for it.
    pub async fn agent_shell(
        &self,
        node: &str,
        vmid: u32,
        script: &str,
        timeout: Duration,
    ) -> Result<AgentExecResult, ProviderError> {
        let started = self
            .agent_exec(node, vmid, &["/bin/sh", "-c", script])
            .await?;
        let pid = started
            .get("pid")
            .and_then(Value::as_u64)
            .ok_or_else(|| ProviderError::Decode("guest agent returned no pid".into()))?;
        self.agent_exec_wait(node, vmid, pid, timeout).await
    }

    /// Sets the guest root password through the agent (password never touches a command line).
    pub async fn agent_set_password(
        &self,
        node: &str,
        vmid: u32,
        username: &str,
        password: &str,
    ) -> Result<(), ProviderError> {
        self.post(
            &format!("/nodes/{node}/qemu/{vmid}/agent/set-user-password"),
            &[
                ("username", username.to_string()),
                ("password", password.to_string()),
            ],
        )
        .await
        .map(|_| ())
    }

    pub async fn agent_chpasswd(
        &self,
        node: &str,
        vmid: u32,
        password: &str,
        timeout: Duration,
    ) -> Result<AgentExecResult, ProviderError> {
        if password.chars().any(char::is_control) {
            return Err(ProviderError::Unsupported("Invalid password format".into()));
        }
        let started = self
            .post(
                &format!("/nodes/{node}/qemu/{vmid}/agent/exec"),
                &[
                    ("command", "/usr/sbin/chpasswd".into()),
                    ("input-data", format!("root:{password}\n")),
                ],
            )
            .await?;
        let pid = started
            .get("pid")
            .and_then(Value::as_u64)
            .ok_or_else(|| ProviderError::Decode("guest agent returned no pid".into()))?;
        self.agent_exec_wait(node, vmid, pid, timeout).await
    }

    /// Generic config write (`POST /config`), used for boot order, ISO mounting and rescue.
    pub async fn set_guest_config(
        &self,
        node: &str,
        vmid: u32,
        form: &[(&str, String)],
    ) -> Result<Value, ProviderError> {
        self.post(&format!("/nodes/{node}/qemu/{vmid}/config"), form)
            .await
    }

    /// Interfaces reported by the QEMU guest agent, as
    /// `[ { name, mac, addresses: [ { address, family, prefix } ] } ]`.
    /// Only global-scope addresses are returned; link-local and loopback entries are dropped.
    /// Errors (agent not installed, guest off) propagate to the caller, which decides
    /// whether that is fatal or a fallback situation.
    pub async fn agent_interfaces(
        &self,
        node: &str,
        vmid: u32,
    ) -> Result<Vec<AgentInterface>, ProviderError> {
        // The dedicated /agent/get-interfaces route answers 501 on some PVE 9 nodes even
        // when the agent itself answers, so interfaces are read through the guest agent's
        // proven exec path instead: `ip -j addr` first, plain `ip addr` as fallback.
        let json_out = self
            .agent_shell(
                node,
                vmid,
                "ip -j addr show 2>/dev/null",
                SHORT_AGENT_TIMEOUT,
            )
            .await;
        if let Ok(r) = json_out {
            if r.exit_code == 0 {
                if let Ok(list) = serde_json::from_str::<Vec<Value>>(r.out_data.trim()) {
                    return Ok(parse_ip_json(&list));
                }
            }
        }
        let text = self
            .agent_shell(
                node,
                vmid,
                "ip -o addr show 2>/dev/null",
                SHORT_AGENT_TIMEOUT,
            )
            .await?;
        if text.exit_code != 0 {
            return Err(ProviderError::Api {
                status: 502,
                message: format!("guest agent: {}", text.err_data.trim()),
            });
        }
        Ok(parse_ip_text(&text.out_data))
    }

    /// Removes config keys (`delete` accepts a comma separated key list).
    pub async fn unset_guest_config(
        &self,
        node: &str,
        vmid: u32,
        keys: &str,
    ) -> Result<Value, ProviderError> {
        self.post(
            &format!("/nodes/{node}/qemu/{vmid}/config"),
            &[("delete", keys.to_string())],
        )
        .await
    }

    /// Backup archives on one storage, as `{ volid, size }`. Used to link a finished
    /// vzdump task to its resulting archive (the task itself does not return the volid).
    pub async fn backup_volumes(
        &self,
        node: &str,
        storage: &str,
    ) -> Result<Vec<(String, i64)>, ProviderError> {
        let items = self
            .get_json::<Value>(
                &format!("/nodes/{node}/storage/{storage}/content"),
                &[("content", "backup")],
            )
            .await?;
        let mut out = Vec::new();
        for v in items.as_array().cloned().unwrap_or_default() {
            let Some(volid) = v.get("volid").and_then(Value::as_str) else {
                continue;
            };
            let size = v.get("size").and_then(Value::as_u64).unwrap_or(0) as i64;
            out.push((volid.to_string(), size));
        }
        Ok(out)
    }

    /// ISO images available on one storage, as `{ volid, size, format }`.
    pub async fn iso_images(&self, node: &str, storage: &str) -> Result<Vec<Value>, ProviderError> {
        let items = self
            .get_json::<Value>(
                &format!("/nodes/{node}/storage/{storage}/content"),
                &[("content", "iso")],
            )
            .await?;
        Ok(items.as_array().cloned().unwrap_or_default())
    }

    /// Guest firewall rules, ordered by position.
    pub async fn firewall_rules(&self, node: &str, vmid: u32) -> Result<Vec<Value>, ProviderError> {
        let items = self
            .get_json::<Value>(&format!("/nodes/{node}/qemu/{vmid}/firewall/rules"), &[])
            .await?;
        Ok(items.as_array().cloned().unwrap_or_default())
    }

    pub async fn add_firewall_rule(
        &self,
        node: &str,
        vmid: u32,
        form: &[(&str, String)],
    ) -> Result<Value, ProviderError> {
        self.post(&format!("/nodes/{node}/qemu/{vmid}/firewall/rules"), form)
            .await
    }

    pub async fn delete_firewall_rule(
        &self,
        node: &str,
        vmid: u32,
        pos: i64,
    ) -> Result<Value, ProviderError> {
        let url_path = format!("/nodes/{node}/qemu/{vmid}/firewall/rules/{pos}");
        self.delete(&url_path).await
    }

    pub async fn firewall_options(&self, node: &str, vmid: u32) -> Result<Value, ProviderError> {
        self.get_json::<Value>(&format!("/nodes/{node}/qemu/{vmid}/firewall/options"), &[])
            .await
    }

    pub async fn set_firewall_options(
        &self,
        node: &str,
        vmid: u32,
        form: &[(&str, String)],
    ) -> Result<Value, ProviderError> {
        self.post(&format!("/nodes/{node}/qemu/{vmid}/firewall/options"), form)
            .await
    }

    /// The guest's current configuration as raw JSON (for ISO / boot order inspection).
    pub async fn guest_config_json(&self, node: &str, vmid: u32) -> Result<Value, ProviderError> {
        self.get_json::<Value>(&format!("/nodes/{node}/qemu/{vmid}/config"), &[])
            .await
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AgentExecResult {
    pub exit_code: i32,
    pub out_data: String,
    pub err_data: String,
}

/// Guest-agent execs finish in well under a second; the timeout only guards a wedged guest.
const SHORT_AGENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// `ip -j addr show` output → interfaces with global-scope addresses.
fn parse_ip_json(list: &[Value]) -> Vec<AgentInterface> {
    let mut out = Vec::new();
    for e in list {
        let name = e.get("ifname").and_then(Value::as_str).unwrap_or_default();
        if name.is_empty() || name == "lo" {
            continue;
        }
        let mac = e
            .get("address")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty() && *m != "00:00:00:00:00:00")
            .map(str::to_string);
        let mut addresses = Vec::new();
        for a in e
            .get("addr_info")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let local = a.get("local").and_then(Value::as_str).unwrap_or_default();
            if is_noise_address(local) {
                continue;
            }
            let family = if local.contains(':') { 6 } else { 4 };
            addresses.push(AgentAddress {
                address: local.to_string(),
                family,
                prefix: a.get("prefixlen").and_then(Value::as_u64).map(|p| p as i16),
            });
        }
        if !addresses.is_empty() {
            out.push(AgentInterface {
                name: name.to_string(),
                mac,
                addresses,
            });
        }
    }
    out
}

/// `ip -o addr show` text output → the same shape. Lines look like:
/// `2: eth0    inet 203.0.113.7/24 brd ... scope global eth0\       valid_lft forever`
fn parse_ip_text(out: &str) -> Vec<AgentInterface> {
    let mut order: Vec<String> = Vec::new();
    let mut ifaces: std::collections::HashMap<String, AgentInterface> =
        std::collections::HashMap::new();
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let (Some(_idx), Some(name), Some(_flag), Some(proto)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if !matches!(proto, "inet" | "inet6") {
            continue;
        }
        let Some(address_with_prefix) = parts.next() else {
            continue;
        };
        if is_noise_address(address_with_prefix) {
            continue;
        }
        let (address, prefix) = address_with_prefix
            .split_once('/')
            .map(|(a, p)| (a.to_string(), p.parse::<i16>().ok()))
            .unwrap_or((address_with_prefix.to_string(), None));
        let family = if proto == "inet6" { 6 } else { 4 };
        let entry = ifaces.entry(name.to_string()).or_insert_with(|| {
            order.push(name.to_string());
            AgentInterface {
                name: name.to_string(),
                mac: None,
                addresses: Vec::new(),
            }
        });
        entry.addresses.push(AgentAddress {
            address,
            family,
            prefix,
        });
    }
    order
        .into_iter()
        .filter_map(|n| ifaces.remove(&n))
        .collect()
}

/// Addresses no customer card needs: loopback and link-local.
fn is_noise_address(addr: &str) -> bool {
    addr.starts_with("127.")
        || addr.starts_with("169.254.")
        || addr.starts_with("fe80:")
        || addr == "::1"
        || addr.is_empty()
}

/// One interface as reported by the QEMU guest agent.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AgentInterface {
    pub name: String,
    pub mac: Option<String>,
    pub addresses: Vec<AgentAddress>,
}

/// One global-scope address on a guest interface.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AgentAddress {
    pub address: String,
    pub family: i16,
    pub prefix: Option<i16>,
}
