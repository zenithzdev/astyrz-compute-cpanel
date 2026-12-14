//! Engine integration test with a fake Discord transport and a real PostgreSQL database.
//!
//! Verifies the behaviours that matter operationally: a joined member, a member who is already
//! present, a permanent 403, a 429 that stops the batch and is retried, a revoked authorization,
//! an expired authorization and a transparent token refresh.
//!
//! Run with `TEST_DATABASE_URL` pointing at a database whose name contains `test`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use astyrz_auth::SecretBox;
use astyrz_discord::api::{DiscordApi, TokenSet};
use astyrz_discord::identity::DiscordUser;
use astyrz_discord::member_pull::PullEngine;
use astyrz_discord::membership::{AddMember, DiscordMember, GuildInfo};
use astyrz_discord::DiscordError;
use astyrz_store::discord as store;
use astyrz_store::users;
use astyrz_store::Db;
use async_trait::async_trait;
use chrono::{Duration, Utc};

#[derive(Default)]
struct FakeDiscord {
    present: Mutex<HashSet<String>>,
    rate_limited_once: Mutex<HashSet<String>>,
    added: Mutex<Vec<String>>,
    refreshed: Mutex<u32>,
}

#[async_trait]
impl DiscordApi for FakeDiscord {
    async fn exchange_code(
        &self,
        _code: &str,
        _verifier: &str,
        _redirect_uri: &str,
    ) -> Result<TokenSet, DiscordError> {
        Err(DiscordError::Protocol("not used".into()))
    }

    async fn refresh_token(&self, _refresh_token: &str) -> Result<TokenSet, DiscordError> {
        *self.refreshed.lock().unwrap() += 1;
        Ok(TokenSet {
            access_token: "refreshed-access".into(),
            refresh_token: Some("rotated-refresh".into()),
            expires_in: 604_800,
            scope: "identify guilds.join".into(),
            token_type: "Bearer".into(),
        })
    }

    async fn revoke_token(&self, _token: &str) -> Result<(), DiscordError> {
        Ok(())
    }

    async fn current_user(&self, _access_token: &str) -> Result<DiscordUser, DiscordError> {
        Err(DiscordError::Protocol("not used".into()))
    }

    async fn get_member(
        &self,
        _guild_id: &str,
        user_id: &str,
    ) -> Result<Option<DiscordMember>, DiscordError> {
        Ok(self
            .present
            .lock()
            .unwrap()
            .contains(user_id)
            .then(|| DiscordMember {
                nick: None,
                joined_at: Some("2024-01-01T00:00:00Z".into()),
                roles: Vec::new(),
            }))
    }

    async fn add_member(
        &self,
        _guild_id: &str,
        user_id: &str,
        _access_token: &str,
    ) -> Result<AddMember, DiscordError> {
        if user_id.ends_with("0003") {
            return Err(DiscordError::Forbidden("Missing Access".into()));
        }
        if user_id.ends_with("0004") {
            let mut once = self.rate_limited_once.lock().unwrap();
            if once.insert(user_id.to_string()) {
                return Err(DiscordError::RateLimited {
                    retry_after_ms: 250,
                    global: false,
                });
            }
        }
        if user_id.ends_with("0005") {
            return Ok(AddMember::AlreadyPresent);
        }
        self.added.lock().unwrap().push(user_id.to_string());
        Ok(AddMember::Joined)
    }

    async fn create_invite(
        &self,
        _guild_id: &str,
        _channel_id: Option<&str>,
    ) -> Result<String, DiscordError> {
        Ok("https://discord.gg/test".into())
    }

    async fn guild_info(&self, guild_id: &str) -> Result<GuildInfo, DiscordError> {
        Ok(GuildInfo {
            id: guild_id.into(),
            name: "Astyrz Test".into(),
            icon: None,
            approximate_member_count: None,
        })
    }
}

async fn setup() -> Option<Db> {
    let url = std::env::var("TEST_DATABASE_URL").ok()?;
    assert!(
        url.contains("test"),
        "refusing to truncate a non-test database"
    );
    let db = Db::connect(&url, 4).await.expect("connect");
    db.migrate().await.expect("migrate");
    sqlx::query(
        "truncate discord_audit_logs, discord_recovery_jobs, discord_guild_consents,
                  discord_memberships, discord_authorizations, discord_oauth_states,
                  discord_destinations, discord_accounts, users cascade",
    )
    .execute(db.pool())
    .await
    .expect("truncate");
    Some(db)
}

async fn account(
    pool: &sqlx::PgPool,
    email: &str,
    discord_id: &str,
    secrets: &SecretBox,
    guild: &str,
    access_expires: chrono::DateTime<Utc>,
    refresh_expires: Option<chrono::DateTime<Utc>>,
) -> (uuid::Uuid, uuid::Uuid) {
    let user = users::create(
        pool,
        users::NewUser {
            email,
            password_hash: "x",
            role: "customer",
            display_name: None,
            plan_id: None,
        },
    )
    .await
    .expect("user")
    .id;
    let a = store::link_account(
        pool,
        store::NewDiscordAccount {
            user_id: user,
            discord_user_id: discord_id,
            username: email,
            global_name: None,
            discriminator: None,
            avatar_hash: None,
            email: None,
            email_verified: false,
        },
    )
    .await
    .expect("account");
    let access = secrets
        .seal(format!("access-{discord_id}").as_bytes())
        .unwrap();
    let refresh = secrets
        .seal(format!("refresh-{discord_id}").as_bytes())
        .unwrap();
    store::upsert_authorization(
        pool,
        a.id,
        store::NewAuthorization {
            access_token_enc: &access,
            refresh_token_enc: Some(&refresh),
            access_expires_at: access_expires,
            refresh_expires_at: refresh_expires,
            scopes: &["identify".into(), "guilds.join".into()],
            token_type: "Bearer",
            guilds_join: true,
            consented: true,
        },
    )
    .await
    .expect("authorization");
    store::set_consent(pool, a.id, guild, true)
        .await
        .expect("consent");
    (user, a.id)
}

#[tokio::test]
async fn engine_joins_retries_and_reports() {
    let Some(db) = setup().await else {
        eprintln!("skipping: TEST_DATABASE_URL is not set");
        return;
    };
    let pool = db.pool();
    let secrets = SecretBox::from_key_bytes(&[9u8; 32]).unwrap();
    let guild = "123456789012345678";
    store::upsert_destination(pool, guild, "Astyrz Test", None, None)
        .await
        .unwrap();

    let now = Utc::now();
    let (_, _a1) = account(
        pool,
        "eng1@example.test",
        "100000000000000001",
        &secrets,
        guild,
        now + Duration::hours(1),
        Some(now + Duration::days(30)),
    )
    .await;
    let (_, _a2) = account(
        pool,
        "eng2@example.test",
        "100000000000000002",
        &secrets,
        guild,
        now + Duration::hours(1),
        Some(now + Duration::days(30)),
    )
    .await;
    let (_, _a3) = account(
        pool,
        "eng3@example.test",
        "100000000000000003",
        &secrets,
        guild,
        now + Duration::hours(1),
        Some(now + Duration::days(30)),
    )
    .await;
    let (_, _a4) = account(
        pool,
        "eng4@example.test",
        "100000000000000004",
        &secrets,
        guild,
        now + Duration::hours(1),
        Some(now + Duration::days(30)),
    )
    .await;
    let (_, _a5) = account(
        pool,
        "eng5@example.test",
        "100000000000000005",
        &secrets,
        guild,
        now + Duration::hours(1),
        Some(now + Duration::days(30)),
    )
    .await;
    // Expired authorization: refresh window has passed.
    let (_, a6) = account(
        pool,
        "eng6@example.test",
        "100000000000000006",
        &secrets,
        guild,
        now + Duration::hours(1),
        Some(now - Duration::hours(1)),
    )
    .await;
    // Access token expired, refresh still valid: the engine must refresh transparently.
    let (_, _a7) = account(
        pool,
        "eng7@example.test",
        "100000000000000007",
        &secrets,
        guild,
        now - Duration::hours(1),
        Some(now + Duration::days(30)),
    )
    .await;

    let fake = Arc::new(FakeDiscord::default());
    fake.present
        .lock()
        .unwrap()
        .insert("100000000000000002".into());

    let engine = PullEngine::new(pool.clone(), secrets.clone(), fake.clone(), 5);
    let job = store::create_job(pool, guild, None, 10).await.expect("job");
    assert_eq!(job.total, 7);

    let first = engine.tick().await;
    assert!(first.rate_limited, "the fake 429 must stop the batch");
    assert!(first.retried >= 1);
    let midway = store::get_job(pool, job.id).await.unwrap().unwrap();
    assert_eq!(midway.status, "running");

    // u4's retry is now due; the rest of the batch runs too.
    sqlx::query("update discord_recovery_results set next_attempt_at = now() where job_id = $1")
        .bind(job.id)
        .execute(pool)
        .await
        .unwrap();

    let second = engine.tick().await;
    assert!(!second.rate_limited);

    let job = store::get_job(pool, job.id).await.unwrap().unwrap();
    assert_eq!(job.status, "completed");
    assert_eq!(job.total, 7);
    assert_eq!(job.processed, 7);
    assert_eq!(job.succeeded, 3);
    assert_eq!(job.already_present, 2);
    assert_eq!(job.failed, 1);
    assert_eq!(job.skipped, 1, "the expired authorization is a skip");
    assert_eq!(*fake.refreshed.lock().unwrap(), 1);

    let counts = store::result_counts(pool, job.id).await.unwrap();
    assert_eq!(counts.expired, 1);
    assert_eq!(counts.joined, 3);

    let auth6 = store::find_authorization(pool, a6).await.unwrap().unwrap();
    assert!(
        auth6.revoked_at.is_none(),
        "expiry is not the same as revocation"
    );

    // Membership bookkeeping was written for the successful paths.
    let joined: i64 = sqlx::query_scalar(
        "select count(*) from discord_memberships where guild_id = $1 and status in ('joined','present')",
    )
    .bind(guild)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(joined, 5, "u1,u2,u4,u5,u7");

    // Audit rows exist for every terminal outcome.
    let audit = store::list_audit(pool, Some(job.id), 100).await.unwrap();
    assert_eq!(audit.len(), 7);

    // A revoked authorization is excluded before any Discord call.
    store::mark_revoked(pool, _a1, "user_revoked")
        .await
        .unwrap();
    let job2 = store::create_job(pool, guild, None, 10)
        .await
        .expect("job2");
    let counts = store::result_counts(pool, job2.id).await.unwrap();
    assert_eq!(counts.skipped, 1, "u1 revoked authorization");
    assert_eq!(counts.pending, 6);
}
