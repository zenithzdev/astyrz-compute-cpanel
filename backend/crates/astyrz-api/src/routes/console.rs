//! Browser console: short-lived ticket minting and the WebSocket proxy.
//!
//! Security properties enforced here:
//!   * a ticket is an HMAC over `vm_id|user_id|expiry` — it cannot be reused for another VM
//!     or another user, and it dies within `console_ticket_ttl_secs`;
//!   * ownership is re-checked when the WebSocket opens, not just when the ticket is minted,
//!     so revoking access takes effect on the next connection;
//!   * the Proxmox VNC ticket and API token stay in this process; the browser only ever sees
//!     our own opaque ticket.

use axum::extract::ws::{Message as AxWsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use astyrz_auth::token::verify_console_ticket_with;
use astyrz_auth::{generate_token, sign_console_ticket_with};
use astyrz_core::rbac::Permission;
use astyrz_proxmox::console::open_console_socket_path;
use astyrz_proxmox::Hypervisor;
use astyrz_store::vms as store_vms;

use crate::error::{ApiError, ApiResult};
use crate::extract::AuthUser;
use crate::state::{AppState, PendingConsole};

#[derive(Debug, Serialize)]
pub struct TicketResponse {
    pub ticket: String,
    pub ws_path: String,
    pub expires_in_secs: i64,
    pub vm_id: Uuid,
    /// VNC protocol password for this one session. Proxmox hands it out with the ticket and
    /// noVNC must present it, or the VNC server drops the connection right after the
    /// WebSocket handshake. It is bound to one VM, dies with the ticket and is useless to
    /// anyone who cannot already reach the panel as this user.
    pub password: Option<String>,
}

/// The signed ticket carries only a random nonce. The node-side WebSocket path and the VNC
/// password stay in process memory until the socket is opened, so neither ends up in a URL
/// or an access log, and the ticket is single-use by construction.
#[derive(Debug, Serialize, Deserialize)]
struct ConsolePayload {
    nonce: String,
}

pub async fn mint_ticket(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<TicketResponse>> {
    auth.require(Permission::VmConsole)?;

    let vm = store_vms::find_owned(state.db.pool(), id, auth.tenant_filter())
        .await?
        .ok_or_else(ApiError::not_found)?;
    auth.require_vm_access(vm.customer_id)?;

    let node = state.node_by_id(vm.node_id).await?;
    let provider = state.provider_for(&node).await?;
    let node_name = vm.node_name.clone().unwrap_or(node.name.clone());

    // Ask Proxmox for a ticket now: if the guest is stopped this fails here, with a clear
    // error, instead of showing the user a black screen inside noVNC.
    let pve = provider.vnc_ticket(&node_name, vm.vmid as u32).await?;
    tracing::info!(vm = %vm.id, vmid = vm.vmid, "console ticket issued: {}", pve.redacted());

    let ttl = state.cfg.console_ticket_ttl_secs;
    let now = chrono::Utc::now().timestamp();
    let nonce = generate_token();
    {
        let mut pending = state.pending_consoles.lock().await;
        // Cheap sweep: tickets live for seconds, the map never has many entries.
        pending.retain(|_, p| p.expires_at > now);
        pending.insert(
            nonce.clone(),
            PendingConsole {
                expires_at: now + ttl,
                vm_id: vm.id,
                path: pve.websocket_path.clone(),
            },
        );
    }
    let payload = serde_json::to_vec(&ConsolePayload { nonce })
        .expect("serialising the console payload cannot fail");
    let ticket = sign_console_ticket_with(
        &state.console_key,
        &vm.id.to_string(),
        &auth.id().to_string(),
        now + ttl,
        &payload,
    );

    Ok(Json(TicketResponse {
        ticket,
        ws_path: format!("/api/v1/vms/{}/console/ws", vm.id),
        expires_in_secs: ttl,
        vm_id: vm.id,
        password: pve.password,
    }))
}

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    pub ticket: String,
}

pub async fn websocket(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Query(q): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    // Verify the ticket *and* the tenant before upgrading.
    let Some(payload) = verify_console_ticket_with(
        &state.console_key,
        &id.to_string(),
        &auth.id().to_string(),
        &q.ticket,
        chrono::Utc::now().timestamp(),
    ) else {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "TICKET_INVALID",
            "That console ticket is invalid or has expired.",
        )
        .into_response();
    };
    if let Err(e) = auth.require(Permission::VmConsole) {
        return e.into_response();
    }
    match store_vms::find_owned(state.db.pool(), id, auth.tenant_filter()).await {
        Ok(Some(vm)) if auth.principal.may_touch_vm(vm.customer_id) => {}
        Ok(_) => return ApiError::not_found().into_response(),
        Err(e) => return ApiError::from(e).into_response(),
    }

    // The ticket is single-use: take the node session out of memory now.
    let Ok(parsed) = serde_json::from_slice::<ConsolePayload>(&payload) else {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "TICKET_INVALID",
            "Malformed console ticket.",
        )
        .into_response();
    };
    let pending = state.pending_consoles.lock().await.remove(&parsed.nonce);
    let Some(pending) =
        pending.filter(|p| p.vm_id == id && p.expires_at >= chrono::Utc::now().timestamp())
    else {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "TICKET_INVALID",
            "That console ticket has already been used or has expired.",
        )
        .into_response();
    };

    ws.max_message_size(4 << 20)
        .max_frame_size(4 << 20)
        .on_upgrade(move |socket| async move {
            auth.supervise(&state, Some(id), async {
                if proxy(state.clone(), id, auth.tenant_filter(), socket, pending)
                    .await
                    .is_err()
                {
                    tracing::warn!(vm = %id, "console connection failed");
                }
            })
            .await;
        })
}

async fn proxy(
    state: AppState,
    vm_id: Uuid,
    owner: Option<Uuid>,
    socket: WebSocket,
    pending: PendingConsole,
) -> Result<(), String> {
    let vm = store_vms::find_owned(state.db.pool(), vm_id, owner)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "vm disappeared".to_string())?;
    let node = state
        .node_by_id(vm.node_id)
        .await
        .map_err(|_| "The server node is unavailable.".to_string())?;
    let provider = state
        .provider_for(&node)
        .await
        .map_err(|_| "The hypervisor provider is unavailable.".to_string())?;

    let header = provider.auth_header_for_console();

    // One vncproxy session per browser console: the path and password were minted together
    // and the browser authenticated against this exact ticket, so re-minting here would
    // hand QEMU a different password than noVNC just sent.
    let upstream =
        open_console_socket_path(provider.host(), &pending.path, &header, node.tls_verify)
            .await
            .map_err(|e| e.to_string())?;

    tracing::info!(vm = %vm_id, vmid = vm.vmid, "console proxy established");

    let (mut up_tx, mut up_rx) = upstream.split();
    let (mut down_tx, mut down_rx) = socket.split();

    loop {
        tokio::select! {
            from_guest = up_rx.next() => {
                match from_guest {
                    Some(Ok(msg)) => {
                        let out = match msg {
                            tokio_tungstenite::tungstenite::Message::Binary(b) => AxWsMessage::Binary(b.to_vec().into()),
                            tokio_tungstenite::tungstenite::Message::Text(t) => AxWsMessage::Text(t.as_str().into()),
                            tokio_tungstenite::tungstenite::Message::Ping(p) => AxWsMessage::Ping(p.to_vec().into()),
                            tokio_tungstenite::tungstenite::Message::Pong(p) => AxWsMessage::Pong(p.to_vec().into()),
                            tokio_tungstenite::tungstenite::Message::Close(_) => break,
                            _ => continue,
                        };
                        if down_tx.send(out).await.is_err() {
                            break;
                        }
                    }
                    Some(Err(_)) | None => break,
                }
            }
            from_browser = down_rx.next() => {
                match from_browser {
                    Some(Ok(msg)) => {
                        let out = match msg {
                            AxWsMessage::Binary(b) => tokio_tungstenite::tungstenite::Message::Binary(b.to_vec().into()),
                            AxWsMessage::Text(t) => tokio_tungstenite::tungstenite::Message::Text(t.as_str().into()),
                            AxWsMessage::Ping(p) => tokio_tungstenite::tungstenite::Message::Ping(p.to_vec().into()),
                            AxWsMessage::Pong(p) => tokio_tungstenite::tungstenite::Message::Pong(p.to_vec().into()),
                            AxWsMessage::Close(_) => break,
                        };
                        if up_tx.send(out).await.is_err() {
                            break;
                        }
                    }
                    Some(Err(_)) | None => break,
                }
            }
        }
    }

    let _ = up_tx
        .send(tokio_tungstenite::tungstenite::Message::Close(None))
        .await;
    tracing::info!(vm = %vm_id, vmid = vm.vmid, "console proxy closed");
    Ok(())
}
