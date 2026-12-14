//! Live-PostgreSQL integration tests for the Discord store.
//!
//! These tests are destructive by design: they truncate the Discord tables between scenarios so
//! that job snapshots ("every linked account") are deterministic. They therefore refuse to run
//! unless `TEST_DATABASE_URL` points at a database whose name contains `test`.
//!
//! Run:
//!   TEST_DATABASE_URL=postgres://astyrz:...@127.0.0.1:5432/astyrz_test \
//!     cargo test -p astyrz-store --test discord_store -- --test-threads=1

use astyrz_store::discord as store;
use astyrz_store::users;
use astyrz_store::Db;
use chrono::{Duration, Utc};
use uuid::Uuid;

async fn setup() -> Option<Db> {
    let url = std::env::var("TEST_DATABASE_URL").ok()?;
    assert!(
        url.contains("test"),
        "refusing to truncate a database that is not clearly a test database: {url}"
    );
    let db = Db::connect(&url, 4).await.expect("connect test database");
    db.migrate().await.expect("migrate test database");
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

async fn user(pool: &sqlx::PgPool, email: &str, role: &str) -> Uuid {
    users::create(
        pool,
        users::NewUser {
            email,
            password_hash: "not-a-real-hash",
            role,
            display_name: None,
            plan_id: None,
        },
    )
    .await
    .expect("create user")
    .id
}

async fn link(
    pool: &sqlx::PgPool,
    user_id: Uuid,
    discord_id: &str,
    name: &str,
) -> store::DiscordAccount {
    store::link_account(
        pool,
        store::NewDiscordAccount {
            user_id,
            discord_user_id: discord_id,
            username: name,
            global_name: Some(name),
            discriminator: Some("0"),
            avatar_hash: None,
            email: Some("member@example.test"),
            email_verified: true,
        },
    )
    .await
    .expect("link account")
}

async fn authorize(pool: &sqlx::PgPool, account_id: Uuid, revoked: bool) {
    let now = Utc::now();
    store::upsert_authorization(
        pool,
        account_id,
        store::NewAuthorization {
            access_token_enc: b"sealed-access-token",
            refresh_token_enc: Some(b"sealed-refresh-token"),
            access_expires_at: now + Duration::hours(1),
            refresh_expires_at: Some(now + Duration::days(30)),
            scopes: &["identify".into(), "email".into(), "guilds.join".into()],
            token_type: "Bearer",
            guilds_join: true,
            consented: true,
        },
    )
    .await
    .expect("authorization");
    if revoked {
        store::mark_revoked(pool, account_id, "test_revocation")
            .await
            .expect("revoke");
    }
}

#[tokio::test]
async fn discord_store_end_to_end() {
    let Some(db) = setup().await else {
        eprintln!("skipping: TEST_DATABASE_URL is not set");
        return;
    };
    let pool = db.pool();

    // ---------------------------------------------------------------- linking
    let u1 = user(pool, "dtest-one@example.test", "customer").await;
    let u2 = user(pool, "dtest-two@example.test", "customer").await;
    let u3 = user(pool, "dtest-three@example.test", "customer").await;
    let u4 = user(pool, "dtest-four@example.test", "customer").await;

    let a1 = link(pool, u1, "111111111111111111", "amber").await;
    let a2 = link(pool, u2, "222222222222222222", "bramble").await;
    let a3 = link(pool, u3, "333333333333333333", "cedar").await;
    let _a4 = link(pool, u4, "444444444444444444", "dune").await;

    // The same Discord account cannot be claimed by a second Astyrz account.
    let duplicate = store::link_account(
        pool,
        store::NewDiscordAccount {
            user_id: u2,
            discord_user_id: "111111111111111111",
            username: "amber",
            global_name: None,
            discriminator: None,
            avatar_hash: None,
            email: None,
            email_verified: false,
        },
    )
    .await;
    assert!(matches!(
        duplicate,
        Err(astyrz_store::StoreError::Conflict(_))
    ));

    // Nor can one Astyrz account silently swap its Discord identity.
    let swap = store::link_account(
        pool,
        store::NewDiscordAccount {
            user_id: u1,
            discord_user_id: "999999999999999999",
            username: "other",
            global_name: None,
            discriminator: None,
            avatar_hash: None,
            email: None,
            email_verified: false,
        },
    )
    .await;
    assert!(matches!(swap, Err(astyrz_store::StoreError::Conflict(_))));

    // Re-linking the same identity updates the profile.
    let refreshed = link(pool, u1, "111111111111111111", "amber-renamed").await;
    assert_eq!(refreshed.id, a1.id);
    assert_eq!(refreshed.username, "amber-renamed");

    // ---------------------------------------------------------------- OAuth state
    let state_bytes = b"state-hash-bytes";
    store::create_oauth_state(
        pool,
        store::NewOAuthState {
            user_id: u1,
            state_hash: state_bytes,
            pkce_verifier_enc: b"sealed-verifier",
            return_path: "/account",
            consent_granted: true,
        },
    )
    .await
    .expect("create state");

    let taken = store::take_oauth_state(pool, state_bytes).await.unwrap();
    assert!(taken.is_some(), "the state must be usable once");
    assert!(
        store::take_oauth_state(pool, state_bytes)
            .await
            .unwrap()
            .is_none(),
        "a replayed state must be rejected"
    );

    // ---------------------------------------------------------------- authorization
    authorize(pool, a1.id, false).await;
    authorize(pool, a2.id, false).await;
    authorize(pool, a3.id, true).await;
    // a4 deliberately has no authorization row.

    let auth = store::find_authorization(pool, a1.id)
        .await
        .unwrap()
        .unwrap();
    assert!(auth.guilds_join);
    assert!(auth.consented_at.is_some());
    assert!(auth.revoked_at.is_none());
    assert_eq!(auth.scopes.len(), 3);

    store::update_tokens(
        pool,
        a1.id,
        store::RefreshedTokens {
            access_token_enc: b"new-access",
            refresh_token_enc: Some(b"new-refresh"),
            access_expires_at: Utc::now() + Duration::hours(2),
            refresh_expires_at: Some(Utc::now() + Duration::days(40)),
        },
    )
    .await
    .unwrap();
    let auth = store::find_authorization(pool, a1.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(auth.access_token_enc, b"new-access");
    assert!(auth.last_refreshed_at.is_some());

    // ---------------------------------------------------------------- destination + consent
    let guild = "123456789012345678";
    store::upsert_destination(pool, guild, "Astyrz Community", None, Some(u1))
        .await
        .expect("destination");
    store::set_consent(pool, a1.id, guild, true).await.unwrap();
    store::set_consent(pool, a3.id, guild, true).await.unwrap();
    let consents = store::list_consents(pool, a1.id).await.unwrap();
    assert_eq!(consents.len(), 1);
    assert_eq!(consents[0].guild_id, guild);

    // ---------------------------------------------------------------- job snapshot
    let job = store::create_job(pool, guild, Some(u1), 5)
        .await
        .expect("create job");
    assert_eq!(job.total, 4);
    assert_eq!(
        job.skipped, 3,
        "no consent, revoked and no authorization are skipped"
    );
    assert_eq!(job.status, "running");

    let counts = store::result_counts(pool, job.id).await.unwrap();
    assert_eq!(counts.pending, 1);
    assert_eq!(counts.skipped, 3);

    // One active job per destination.
    let second = store::create_job(pool, guild, Some(u1), 5).await;
    assert!(matches!(second, Err(astyrz_store::StoreError::Busy(_))));

    // ---------------------------------------------------------------- claim and finish
    let due = store::due_results(pool, job.id, 10).await.unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].discord_user_id, "111111111111111111");

    let claimed = store::claim_result(pool, due[0].id).await.unwrap();
    assert!(claimed.is_some());
    assert_eq!(claimed.as_ref().unwrap().attempts, 1);
    assert!(
        store::claim_result(pool, due[0].id)
            .await
            .unwrap()
            .is_none(),
        "a claimed result cannot be claimed twice"
    );

    // A retry does not move the progress counter.
    store::finish_result(
        pool,
        due[0].id,
        store::FinishResult {
            outcome: store::ResultOutcome::Retry,
            error_code: Some("rate_limited"),
            error_message: Some("retrying"),
            next_attempt_at: Some(Utc::now() + Duration::seconds(10)),
        },
    )
    .await
    .unwrap();
    let job = store::get_job(pool, job.id).await.unwrap().unwrap();
    assert_eq!(job.processed, 0);

    // Make it due again, claim and finish as joined.
    sqlx::query("update discord_recovery_results set next_attempt_at = now() where id = $1")
        .bind(due[0].id)
        .execute(pool)
        .await
        .unwrap();
    let claimed = store::claim_result(pool, due[0].id).await.unwrap().unwrap();
    store::finish_result(
        pool,
        claimed.id,
        store::FinishResult {
            outcome: store::ResultOutcome::Joined,
            error_code: None,
            error_message: None,
            next_attempt_at: None,
        },
    )
    .await
    .unwrap();

    let job = store::get_job(pool, job.id).await.unwrap().unwrap();
    assert_eq!(job.processed, 1);
    assert_eq!(job.succeeded, 1);
    assert!(store::complete_if_done(pool, job.id).await.unwrap());
    let job = store::get_job(pool, job.id).await.unwrap().unwrap();
    assert_eq!(job.status, "completed");

    // Finishing twice is a no-op.
    store::finish_result(
        pool,
        claimed.id,
        store::FinishResult {
            outcome: store::ResultOutcome::Failed,
            error_code: Some("should_not_apply"),
            error_message: None,
            next_attempt_at: None,
        },
    )
    .await
    .unwrap();
    let job = store::get_job(pool, job.id).await.unwrap().unwrap();
    assert_eq!(job.failed, 0);

    // ---------------------------------------------------------------- pause / resume / cancel
    let job2 = store::create_job(pool, guild, Some(u1), 5)
        .await
        .expect("second job");
    assert_eq!(job2.total, 4);
    let paused = store::transition(pool, job2.id, "pause")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paused.status, "paused");
    // Pausing twice is idempotent.
    let paused = store::transition(pool, job2.id, "pause")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paused.status, "paused");
    let resumed = store::transition(pool, job2.id, "resume")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.status, "running");
    let cancelled = store::transition(pool, job2.id, "cancel")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cancelled.status, "cancelled");
    assert_eq!(cancelled.skipped, 4);
    assert_eq!(cancelled.processed, 1);
    assert_eq!(
        store::due_results(pool, job2.id, 10).await.unwrap().len(),
        0,
        "cancel removes all pending work"
    );

    // ---------------------------------------------------------------- stats and search
    let stats = store::global_stats(pool).await.unwrap();
    assert_eq!(stats.total_accounts, 4);
    assert_eq!(stats.eligible, 2, "a1 and a2 granted guilds.join");
    assert_eq!(stats.revoked, 1);
    assert_eq!(stats.not_authorized, 1);

    let revoked = store::list_accounts(
        pool,
        store::AccountFilter {
            q: None,
            status: Some("revoked".into()),
        },
        50,
        0,
    )
    .await
    .unwrap();
    assert_eq!(revoked.len(), 1);
    assert_eq!(revoked[0].discord_user_id, "333333333333333333");

    let by_name = store::list_accounts(
        pool,
        store::AccountFilter {
            q: Some("bramble".into()),
            status: None,
        },
        50,
        0,
    )
    .await
    .unwrap();
    assert_eq!(by_name.len(), 1);
    assert_eq!(by_name[0].user_id, u2);

    let report = store::report_rows(pool, job2.id).await.unwrap();
    assert_eq!(report.len(), 4);
    let audit = store::list_audit(pool, Some(job2.id), 100).await.unwrap();
    assert!(
        audit.is_empty(),
        "no member results were produced by the cancelled job"
    );

    // ---------------------------------------------------------------- membership + disconnect
    store::record_membership(pool, a1.id, guild, "joined", None)
        .await
        .unwrap();
    store::record_membership(pool, a1.id, guild, "present", None)
        .await
        .unwrap();
    let stats = store::global_stats(pool).await.unwrap();
    assert_eq!(stats.memberships_present, 1);

    // Disconnecting removes the account and its authorization; historical results survive with
    // a null account id.
    assert!(store::delete_account(pool, a2.id).await.unwrap());
    assert!(store::find_account_by_user(pool, u2)
        .await
        .unwrap()
        .is_none());
    let still_there: i64 =
        sqlx::query_scalar("select count(*) from discord_recovery_results where job_id = $1")
            .bind(job2.id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(still_there, 4);
}
