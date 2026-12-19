//! Run only on a disposable *_test database, without a panel or worker attached.
use astyrz_store::{backups, error::StoreError, jobs, operations, users, vms, vps_sections, Db};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires isolated PostgreSQL; see audit runbook"]
async fn tenant_replay_and_queue_races() -> Result<(), Box<dyn std::error::Error>> {
    let db = Db::connect(&std::env::var("TEST_DATABASE_URL")?, 8).await?;
    db.assert_test_database().await?;
    db.migrate().await?;
    let pool = db.pool();
    let key = Uuid::new_v4().to_string();
    let mut owners = Vec::new();
    for n in 0..2 {
        let user = users::create(
            pool,
            users::NewUser {
                email: &format!("{n}-{key}@example.invalid"),
                password_hash: "disabled",
                role: "customer",
                display_name: None,
                plan_id: None,
            },
        )
        .await?;
        owners.push(user.id);
    }
    let node: Uuid = sqlx::query_scalar(
        "insert into nodes(name,api_url,api_token_id,api_token_secret,enabled)
        values ($1, 'https://example.invalid','unused',decode('00','hex'),false) returning id",
    )
    .bind(&key)
    .fetch_one(pool)
    .await?;
    let vm: Uuid = sqlx::query_scalar(
        "insert into vms(node_id,vmid,name,customer_id)
        values($1,101,'inventory-1',$2) returning id",
    )
    .bind(node)
    .bind(owners[0])
    .fetch_one(pool)
    .await?;
    let make = |actor| operations::NewOperation {
        kind: "power.start",
        vm_id: Some(vm),
        node_id: Some(node),
        customer_id: Some(owners[0]),
        actor_id: Some(actor),
        idempotency_key: Some(&key),
        payload: json!({"action":"start"}),
        timeout_secs: 120,
    };
    let (a, b) = tokio::try_join!(
        operations::enqueue(pool, make(owners[0])),
        operations::enqueue(pool, make(owners[0]))
    )?;
    assert_eq!(a.0.id, b.0.id);
    assert_ne!(a.1, b.1);
    assert!(operations::enqueue(pool, make(owners[1])).await.is_err());
    assert!(vms::set_customer(pool, vm, Some(owners[1])).await.is_err());
    operations::succeed(pool, a.0.id, None).await?;
    vms::set_customer(pool, vm, Some(owners[1])).await?;
    assert!(operations::enqueue(pool, make(owners[0])).await.is_err());
    assert!(operations::list_for_vm(pool, vm, Some(owners[1]), 25, 0)
        .await?
        .is_empty());
    assert_eq!(
        vms::sync_states(pool, node, &[101], &["running".into()]).await?,
        1
    );
    assert_eq!(
        vms::sync_states(pool, node, &[101], &["running".into()]).await?,
        0
    );
    let (_, count) =
        vms::inventory_page(pool, Some(owners[0]), false, Some("inventory"), 25, 0).await?;
    assert_eq!(count, 0);

    let tokens = [Uuid::new_v4(), Uuid::new_v4()];
    tokio::try_join!(
        users::create_verification(pool, owners[0], "password_reset", tokens[0].as_bytes(), 10),
        users::create_verification(pool, owners[0], "password_reset", tokens[1].as_bytes(), 10)
    )?;
    let active: i64 = sqlx::query_scalar(
        "select count(*) from verification_tokens where user_id=$1 and used_at is null",
    )
    .bind(owners[0])
    .fetch_one(pool)
    .await?;
    assert_eq!(active, 1);

    let id = jobs::enqueue(
        pool,
        jobs::NewJob {
            kind: "test",
            payload: json!({}),
            idempotency_key: Some(key),
            run_at: None,
            max_attempts: Some(2),
            priority: Some(-100),
            created_by: None,
        },
    )
    .await?
    .unwrap();
    let (first, second) = tokio::try_join!(
        jobs::claim(pool, "first", 60),
        jobs::claim(pool, "second", 60)
    )?;
    let claims: Vec<_> = [first, second]
        .into_iter()
        .flatten()
        .filter(|j| j.id == id)
        .collect();
    assert_eq!(claims.len(), 1);
    let worker = claims[0].lease_owner.as_deref().unwrap();
    assert!(jobs::extend_lease(pool, id, worker, 60).await?);
    assert!(jobs::cancel(pool, id).await?);
    assert!(!jobs::extend_lease(pool, id, worker, 60).await?);
    assert!(!jobs::succeed(pool, id, worker, json!({})).await?);
    Ok(())
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL; see audit runbook"]
async fn provider_reservations_and_completion() -> Result<(), Box<dyn std::error::Error>> {
    let db = Db::connect(&std::env::var("TEST_DATABASE_URL")?, 8).await?;
    db.assert_test_database().await?;
    db.migrate().await?;
    let pool = db.pool();
    let key = Uuid::new_v4().to_string();
    let owner:Uuid=sqlx::query_scalar("with p as (
         insert into plans(name,slug,cpu_cores,snapshot_limit,backup_limit) values ('test',$1,3,1,1) returning id)
         insert into users(email,role,password_hash,plan_id)
         select $2,'customer','disabled',id from p returning id")
        .bind(&key).bind(format!("{key}@example.invalid")).fetch_one(pool).await?;
    let node: Uuid = sqlx::query_scalar(
        "insert into nodes(name,api_url,api_token_id,api_token_secret,enabled)
        values ($1,'https://example.invalid','unused',decode('00','hex'),false) returning id",
    )
    .bind(&key)
    .fetch_one(pool)
    .await?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "insert into vms(node_id,vmid,name,customer_id)
        select $1,i,'test-'||i,$2 from generate_series(101,102) i returning id",
    )
    .bind(node)
    .bind(owner)
    .fetch_all(pool)
    .await?;
    let op = |kind, vm_id, payload| operations::NewOperation {
        kind,
        vm_id: Some(vm_id),
        node_id: Some(node),
        customer_id: Some(owner),
        actor_id: Some(owner),
        idempotency_key: None,
        payload,
        timeout_secs: 60,
    };
    for (kind, payload) in [
        ("vm.resize", json!({"vcpus":2})),
        ("snapshot.create", json!({"name":"test-snapshot"})),
        ("backup.create", json!({"storage":"local"})),
    ] {
        let (one, two) = tokio::join!(
            operations::enqueue(pool, op(kind, ids[0], payload.clone())),
            operations::enqueue(pool, op(kind, ids[1], payload))
        );
        let row = match (one, two) {
            (Ok((row, true)), Err(StoreError::Quota(_)))
            | (Err(StoreError::Quota(_)), Ok((row, true))) => row,
            (Err(e), _) | (_, Err(e)) => return Err(e.into()),
            _ => panic!("admissions exceeded {kind} quota"),
        };
        operations::attach_upid(pool, row.id, "test-task").await?;
        assert!(operations::attach_upid(pool, row.id, "another-task")
            .await
            .is_err());
        let vm = row.vm_id.unwrap();
        if kind == "backup.create" {
            let id: Uuid = serde_json::from_value(row.payload["backup_id"].clone())?;
            assert_eq!(
                backups::find_by_id(pool, id).await?.unwrap().operation_id,
                Some(row.id)
            );
            sqlx::query("update operations set timeout_at=now()-interval '1 minute' where id=$1")
                .bind(row.id)
                .execute(pool)
                .await?;
            operations::expire_timed_out(pool).await?;
            assert_eq!(
                backups::find_by_id(pool, id).await?.unwrap().status,
                "failed"
            );
            assert!(
                operations::succeed(pool, row.id, Some(json!({"volid":"late"})))
                    .await
                    .is_err()
            );
            let (retry, _) =
                operations::enqueue(pool, op(kind, vm, json!({"storage":"local"}))).await?;
            operations::succeed(
                pool,
                retry.id,
                Some(json!({"volid":"local:backup/example","size_bytes":17})),
            )
            .await?;
            let bid: Uuid = serde_json::from_value(retry.payload["backup_id"].clone())?;
            let backup = backups::find_by_id(pool, bid).await?.unwrap();
            assert_eq!(backup.status, "ok");
            assert_eq!(backup.size_bytes, Some(17));
        } else {
            assert!(vms::list_snapshots(pool, vm).await?.is_empty());
            operations::succeed(pool, row.id, None).await?;
            assert!(operations::fail(pool, row.id, "LATE", "late", false)
                .await
                .is_err());
            if kind == "snapshot.create" {
                assert_eq!(vms::list_snapshots(pool, vm).await?.len(), 1);
                let (delete, _) =
                    operations::enqueue(pool, op("snapshot.delete", vm, row.payload)).await?;
                operations::succeed(pool, delete.id, None).await?;
                assert!(vms::list_snapshots(pool, vm).await?.is_empty());
            } else {
                assert_eq!(vms::find_by_id(pool, vm).await?.unwrap().vcpus, 2);
            }
        }
    }
    let clone = |vm| {
        op(
            "vm.clone",
            vm,
            json!({"new_vmid":105,"name":"cloned","target_owner":owner}),
        )
    };
    assert!(matches!(
        operations::enqueue(pool, clone(ids[0])).await,
        Err(StoreError::Quota(_))
    ));
    sqlx::query("update users set plan_id=null where id=$1")
        .bind(owner)
        .execute(pool)
        .await?;
    let (cloned, _) = operations::enqueue(pool, clone(ids[0])).await?;
    assert!(operations::enqueue(pool, clone(ids[1])).await.is_err());
    assert!(vms::set_customer(pool, ids[0], None).await.is_err());
    operations::succeed(pool, cloned.id, None).await?;
    assert_eq!(
        vms::find_by_node_vmid(pool, node, 105)
            .await?
            .unwrap()
            .customer_id,
        Some(owner)
    );
    let vm = vms::find_by_id(pool, ids[0]).await?.unwrap();
    let (rotation, _) = operations::enqueue(pool, op("vm.credential", vm.id, json!({}))).await?;
    assert!(
        operations::enqueue(pool, op("vm.credential", vm.id, json!({})))
            .await
            .is_err()
    );
    vps_sections::finish_credential(pool, &vm, rotation.id, &[1, 2]).await?;
    assert!(vps_sections::credential_sealed(pool, &vm).await?.is_some());
    let (install, _) =
        operations::enqueue(pool, op("vm.reinstall", vm.id, json!({"step":0}))).await?;
    let claimed = operations::claim_next(pool, &["vm.reinstall".into()])
        .await?
        .unwrap();
    assert_eq!(claimed.id, install.id);
    assert!(operations::checkpoint_reinstall(pool, install.id, 1).await?);
    operations::fail(pool, install.id, "STOP", "test stop", false).await?;
    assert!(!operations::checkpoint_reinstall(pool, install.id, 2).await?);
    assert!(vps_sections::credential_sealed(pool, &vm).await?.is_none());
    assert!(!users::delete_unused(pool, owner, &format!("{key}@example.invalid")).await?);
    let dest: Uuid = sqlx::query_scalar(
        "insert into nodes(name,api_url,api_token_id,api_token_secret,enabled)
        values ($1,'https://example.invalid','unused',decode('00','hex'),false) returning id",
    )
    .bind(format!("dest-{key}"))
    .fetch_one(pool)
    .await?;
    let (migration, _) = operations::enqueue(
        pool,
        op(
            "vm.migrate",
            vm.id,
            json!({"target":format!("dest-{key}"),"target_node_id":dest}),
        ),
    )
    .await?;
    assert_eq!(vms::find_by_id(pool, vm.id).await?.unwrap().node_id, node);
    operations::succeed(pool, migration.id, None).await?;
    assert_eq!(vms::find_by_id(pool, vm.id).await?.unwrap().node_id, dest);
    assert!(!astyrz_store::billing::set_billing_state(pool, vm.id, owner, "suspended").await?);
    sqlx::query("update vms set expires_at=now()-interval '1 minute' where id=$1")
        .bind(vm.id)
        .execute(pool)
        .await?;
    assert!(astyrz_store::billing::set_billing_state(pool, vm.id, owner, "suspended").await?);
    assert!(!astyrz_store::billing::set_billing_state(pool, vm.id, owner, "active").await?);
    Ok(())
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL; see audit runbook"]
async fn local_schedule_dispatch_and_transfer() -> Result<(), Box<dyn std::error::Error>> {
    let db = Db::connect(&std::env::var("TEST_DATABASE_URL")?, 8).await?;
    db.assert_test_database().await?;
    db.migrate().await?;
    let pool = db.pool();
    let key = Uuid::new_v4().to_string();
    let owner = users::create(
        pool,
        users::NewUser {
            email: &format!("{key}@example.invalid"),
            role: "customer",
            password_hash: "disabled",
            display_name: None,
            plan_id: None,
        },
    )
    .await?
    .id;
    let vm:Uuid=sqlx::query_scalar("with n as (insert into nodes(name,api_url,api_token_id,api_token_secret,enabled)
        values ($1,'https://example.invalid','unused',decode('00','hex'),false) returning id)
        insert into vms(node_id,vmid,name,customer_id) select id,101,'scheduled',$2 from n returning id")
        .bind(&key).bind(owner).fetch_one(pool).await?;
    let vm = vms::find_by_id(pool, vm).await?.unwrap();
    let s = vps_sections::schedule_create(
        pool,
        &vm,
        "backup",
        "00:00",
        None,
        "Asia/Kathmandu",
        Some(owner),
    )
    .await?;
    assert_eq!(jobs::enqueue_vm_due(pool, false, false).await?, 0);
    // A test that straddles the minute boundary should use the new wall clock.
    let mut queued = 0;
    for _ in 0..2 {
        sqlx::query(
            "update vm_schedules set created_at=now()-interval '1 day',
            time_of_day=to_char(now() at time zone timezone,'HH24:MI'),
            weekday=extract(dow from now() at time zone timezone)::smallint where id=$1",
        )
        .bind(s.id)
        .execute(pool)
        .await?;
        let (a, b) = tokio::try_join!(
            jobs::enqueue_vm_due(pool, true, true),
            jobs::enqueue_vm_due(pool, true, true)
        )?;
        queued += a + b;
        if queued > 0 {
            break;
        }
    }
    assert_eq!(queued, 1);
    let job: Uuid = sqlx::query_scalar(
        "update jobs set priority=-100 where payload->>'schedule_id'=$1 returning id",
    )
    .bind(s.id.to_string())
    .fetch_one(pool)
    .await?;
    let claim = jobs::claim(pool, "dispatch", 60).await?.unwrap();
    assert_eq!(claim.id, job);
    assert!(jobs::schedule_authorized(pool, job).await?);
    jobs::record_dispatch(pool, job, "submitted").await?;
    vms::set_customer(pool, vm.id, None).await?;
    assert!(!jobs::schedule_authorized(pool, job).await?);
    assert!(!vps_sections::schedules_list(pool, vm.id).await?[0].enabled);
    assert!(vps_sections::schedule_toggle(pool, &vm, s.id, true, owner)
        .await
        .is_err());
    jobs::cancel(pool, job).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL; see audit runbook"]
async fn reinstall_publication_and_cleanup_guards() -> Result<(), Box<dyn std::error::Error>> {
    let db = Db::connect(&std::env::var("TEST_DATABASE_URL")?, 8).await?;
    db.assert_test_database().await?;
    db.migrate().await?;
    let pool = db.pool();
    let key = Uuid::new_v4().to_string();
    let owner = users::create(
        pool,
        users::NewUser {
            email: &format!("reinstall-{key}@example.invalid"),
            password_hash: "disabled",
            role: "customer",
            display_name: None,
            plan_id: None,
        },
    )
    .await?
    .id;
    let node: Uuid = sqlx::query_scalar(
        "insert into nodes(name,api_url,api_token_id,api_token_secret,enabled)
        values ($1,'https://example.invalid','unused',decode('00','hex'),false) returning id",
    )
    .bind(format!("node-{key}"))
    .fetch_one(pool)
    .await?;
    let vm_id: Uuid = sqlx::query_scalar(
        "insert into vms(node_id,vmid,name,customer_id,ostemplate)
        values ($1,301,'reinstall-target',$2,'local:vztmpl/old.tar.zst') returning id",
    )
    .bind(node)
    .bind(owner)
    .fetch_one(pool)
    .await?;
    let vm = vms::find_by_id(pool, vm_id).await?.unwrap();
    let enqueue = |template: &str| operations::NewOperation {
        kind: "vm.reinstall",
        vm_id: Some(vm.id),
        node_id: Some(node),
        customer_id: Some(owner),
        actor_id: Some(owner),
        idempotency_key: None,
        payload: json!({"step":0,"template":template}),
        timeout_secs: 300,
    };
    let template = "local:vztmpl/new.tar.zst";
    let (op, _) = operations::enqueue(pool, enqueue(template)).await?;
    assert_eq!(
        operations::claim_next(pool, &["vm.reinstall".into()])
            .await?
            .unwrap()
            .id,
        op.id
    );
    for step in 1..=6 {
        assert!(operations::checkpoint_reinstall(pool, op.id, step).await?);
    }
    operations::finish_reinstall(
        pool,
        &vm,
        op.id,
        json!({"template":template,"username":"root","note":"verified"}),
        Some(&[7, 8, 9]),
    )
    .await?;
    let published = vms::find_by_id(pool, vm.id).await?.unwrap();
    assert_eq!(published.ostemplate.as_deref(), Some(template));
    assert_eq!(published.state, "running");
    assert_eq!(
        vps_sections::credential_sealed(pool, &published).await?,
        Some(vec![7, 8, 9])
    );
    assert!(operations::finish_reinstall(
        pool,
        &published,
        op.id,
        json!({"template":template,"username":"root"}),
        Some(&[1]),
    )
    .await
    .is_err());

    // A suspended operator cannot publish a later attempt or overwrite the credential.
    let (blocked, _) = operations::enqueue(pool, enqueue("local:vztmpl/other.tar.zst")).await?;
    assert_eq!(
        operations::claim_next(pool, &["vm.reinstall".into()])
            .await?
            .unwrap()
            .id,
        blocked.id
    );
    for step in 1..=6 {
        assert!(operations::checkpoint_reinstall(pool, blocked.id, step).await?);
    }
    sqlx::query("update users set status='suspended' where id=$1")
        .bind(owner)
        .execute(pool)
        .await?;
    assert!(operations::finish_reinstall(
        pool,
        &published,
        blocked.id,
        json!({"template":"local:vztmpl/other.tar.zst","username":"root"}),
        Some(&[4, 5, 6]),
    )
    .await
    .is_err());
    assert_eq!(
        vms::find_by_id(pool, vm.id)
            .await?
            .unwrap()
            .ostemplate
            .as_deref(),
        Some(template)
    );
    let stored: Vec<u8> =
        sqlx::query_scalar("select password_enc from vm_credentials where vm_id=$1")
            .bind(vm.id)
            .fetch_one(pool)
            .await?;
    assert_eq!(stored, vec![7, 8, 9]);
    sqlx::query("update users set status='active' where id=$1")
        .bind(owner)
        .execute(pool)
        .await?;
    operations::fail(pool, blocked.id, "STOP", "test stop", false).await?;

    // Cleanup jobs are trusted only while they still own the exact inventory they created.
    let vm2: Uuid = sqlx::query_scalar(
        "insert into vms(node_id,vmid,name,customer_id)
        values ($1,302,'cleanup-target',$2) returning id",
    )
    .bind(node)
    .bind(owner)
    .fetch_one(pool)
    .await?;
    let pool_id: Uuid = sqlx::query_scalar(
        "insert into ip_pools(name,cidr,family) values ($1,'192.0.2.0/29',4) returning id",
    )
    .bind(format!("cleanup-{key}"))
    .fetch_one(pool)
    .await?;
    let address: Uuid = sqlx::query_scalar(
        "insert into ip_addresses(pool_id,address,prefix_len,status,vm_id,customer_id,assigned_at)
        values ($1,'192.0.2.1',29,'assigned',$2,$3,now()-interval '1 minute') returning id",
    )
    .bind(pool_id)
    .bind(vm2)
    .bind(owner)
    .fetch_one(pool)
    .await?;
    sqlx::query(
        "insert into vm_ips(vm_id,address,prefix_len,family,is_primary)
        values ($1,'192.0.2.1',29,4,true)",
    )
    .bind(vm2)
    .execute(pool)
    .await?;
    assert!(
        astyrz_store::ipam::release_all_for_vm(pool, vm2, Uuid::new_v4())
            .await
            .is_err()
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("select status from ip_addresses where id=$1")
            .bind(address)
            .fetch_one(pool)
            .await?,
        "assigned"
    );
    let job = jobs::enqueue(
        pool,
        jobs::NewJob {
            kind: "provision.cleanup",
            payload: json!({"vm_id":vm2,"node_id":node,"customer_id":owner}),
            idempotency_key: Some(format!("cleanup-{key}")),
            run_at: None,
            max_attempts: Some(1),
            priority: Some(-1000),
            created_by: None,
        },
    )
    .await?
    .unwrap();
    sqlx::query(
        "update jobs set status='running',lease_owner='test',lease_expires_at=now()+interval '1 minute',
         attempts=1 where id=$1",
    )
    .bind(job)
    .execute(pool)
    .await?;
    assert_eq!(
        astyrz_store::ipam::release_all_for_vm(pool, vm2, job).await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("select status from ip_addresses where id=$1")
            .bind(address)
            .fetch_one(pool)
            .await?,
        "free"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("select count(*) from vm_ips where vm_id=$1")
            .bind(vm2)
            .fetch_one(pool)
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL; see audit runbook"]
async fn address_approvals_are_atomic_and_requests_expire_with_ownership(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = Db::connect(&std::env::var("TEST_DATABASE_URL")?, 8).await?;
    db.assert_test_database().await?;
    db.migrate().await?;
    let pool = db.pool();
    let key = Uuid::new_v4().to_string();
    let mut owners = Vec::new();
    for n in 0..2 {
        owners.push(
            users::create(
                pool,
                users::NewUser {
                    email: &format!("ipam-{n}-{key}@example.invalid"),
                    password_hash: "disabled",
                    role: "customer",
                    display_name: None,
                    plan_id: None,
                },
            )
            .await?
            .id,
        );
    }
    let node: Uuid = sqlx::query_scalar(
        "insert into nodes(name,api_url,api_token_id,api_token_secret,enabled)
        values ($1,'https://example.invalid','unused',decode('00','hex'),false) returning id",
    )
    .bind(format!("ipam-node-{key}"))
    .fetch_one(pool)
    .await?;
    let vm: Uuid = sqlx::query_scalar(
        "insert into vms(node_id,vmid,name,customer_id)
        values ($1,401,'ipam-target',$2) returning id",
    )
    .bind(node)
    .bind(owners[0])
    .fetch_one(pool)
    .await?;
    let large = astyrz_store::ipam::create_pool(
        pool,
        &format!("large-{key}"),
        &astyrz_store::ipam::parse_cidr("198.51.100.0/29").unwrap(),
        None,
        &[],
        None,
        true,
        None,
    )
    .await?;
    let small = astyrz_store::ipam::create_pool(
        pool,
        &format!("small-{key}"),
        &astyrz_store::ipam::parse_cidr("203.0.113.0/30").unwrap(),
        None,
        &[],
        None,
        true,
        None,
    )
    .await?;
    let request =
        astyrz_store::ipam::create_request(pool, owners[0], vm, 2, Some("test grant")).await?;
    assert!(matches!(
        astyrz_store::ipam::create_request(pool, owners[0], vm, 1, None).await,
        Err(StoreError::RequestExists)
    ));
    let (a, b) = tokio::join!(
        astyrz_store::ipam::decide_request(
            pool,
            request.id,
            "approved",
            None,
            owners[0],
            Some(large)
        ),
        astyrz_store::ipam::decide_request(
            pool,
            request.id,
            "approved",
            None,
            owners[0],
            Some(large)
        )
    );
    let a = a?;
    let b = b?;
    assert_eq!((a.is_some() as usize) + (b.is_some() as usize), 1);
    let (approved, addresses) = a.or(b).unwrap();
    assert_eq!(approved.status, "approved");
    assert_eq!(addresses.len(), 2);
    let assigned: i64 = sqlx::query_scalar(
        "select count(distinct address) from ip_addresses
         where pool_id=$1 and status='assigned' and vm_id=$2",
    )
    .bind(large)
    .bind(vm)
    .fetch_one(pool)
    .await?;
    assert_eq!(assigned, 2);

    // A request that cannot be filled must leave no partial allocation and stay pending.
    let oversized =
        astyrz_store::ipam::create_request(pool, owners[0], vm, 3, Some("too many")).await?;
    assert!(matches!(
        astyrz_store::ipam::decide_request(
            pool,
            oversized.id,
            "approved",
            None,
            owners[0],
            Some(small)
        )
        .await,
        Err(StoreError::PoolExhausted)
    ));
    assert_eq!(
        sqlx::query_scalar::<_, String>("select status from ip_requests where id=$1")
            .bind(oversized.id)
            .fetch_one(pool)
            .await?,
        "pending"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "select count(*) from ip_addresses where pool_id=$1 and status='assigned'"
        )
        .bind(small)
        .fetch_one(pool)
        .await?,
        0
    );
    assert!(astyrz_store::ipam::decide_request(
        pool,
        oversized.id,
        "rejected",
        Some("not enough space"),
        owners[0],
        None
    )
    .await?
    .is_some());

    let pending =
        astyrz_store::ipam::create_request(pool, owners[0], vm, 1, Some("before transfer")).await?;
    vms::set_customer(pool, vm, Some(owners[1])).await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>("select status from ip_requests where id=$1")
            .bind(pending.id)
            .fetch_one(pool)
            .await?,
        "withdrawn"
    );
    assert!(astyrz_store::ipam::decide_request(
        pool,
        pending.id,
        "approved",
        None,
        owners[1],
        Some(large)
    )
    .await?
    .is_none());
    Ok(())
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL; see audit runbook"]
async fn cleanup_and_billing_preserve_account_history() -> Result<(), Box<dyn std::error::Error>> {
    let db = Db::connect(&std::env::var("TEST_DATABASE_URL")?, 8).await?;
    db.assert_test_database().await?;
    db.migrate().await?;
    let pool = db.pool();
    let key = Uuid::new_v4().to_string();
    let user = users::create(
        pool,
        users::NewUser {
            email: &format!("stale-{key}@example.invalid"),
            password_hash: "disabled",
            role: "customer",
            display_name: None,
            plan_id: None,
        },
    )
    .await?
    .id;
    sqlx::query("update users set created_at=now()-interval '30 days' where id=$1")
        .bind(user)
        .execute(pool)
        .await?;
    users::add_ssh_key(pool, user, "test", "ssh-ed25519 AAAATEST", &key).await?;
    assert!(!users::delete_unused(pool, user, &format!("stale-{key}@example.invalid")).await?);
    assert!(
        sqlx::query_scalar::<_, bool>("select exists(select from users where id=$1)")
            .bind(user)
            .fetch_one(pool)
            .await?
    );
    sqlx::query("delete from ssh_keys where user_id=$1")
        .bind(user)
        .execute(pool)
        .await?;
    assert!(users::delete_unused(pool, user, &format!("stale-{key}@example.invalid")).await?);

    let customer = users::create(
        pool,
        users::NewUser {
            email: &format!("billing-{key}@example.invalid"),
            password_hash: "disabled",
            role: "customer",
            display_name: None,
            plan_id: None,
        },
    )
    .await?
    .id;
    sqlx::query("update users set created_at=now()-interval '30 days' where id=$1")
        .bind(customer)
        .execute(pool)
        .await?;
    sqlx::query(
        "insert into tickets(customer_id,subject,department,priority,status)
        values ($1,'Printer on fire','technical','normal','open')",
    )
    .bind(customer)
    .execute(pool)
    .await?;
    assert!(
        !users::delete_unused(pool, customer, &format!("billing-{key}@example.invalid")).await?
    );

    for (n, status, due) in [
        ("1", "open", "now() + interval '2 days'"),
        ("2", "issued", "now() + interval '1 day'"),
        ("3", "overdue", "now() - interval '1 day'"),
        ("4", "paid", "now() - interval '2 days'"),
    ] {
        sqlx::query(&format!(
            "insert into invoices(number,customer_id,status,currency,total_cents,due_at)
             values ($1,$2,$3,'USD',1000,{due})"
        ))
        .bind(format!("{key}-{n}"))
        .bind(customer)
        .bind(status)
        .execute(pool)
        .await?;
    }
    let outstanding = astyrz_store::billing::outstanding_invoices(pool, customer).await?;
    assert_eq!(outstanding.len(), 3);
    assert!(outstanding.iter().all(|i| i.status != "paid"));
    let summary = astyrz_store::billing::summary(pool, Some(customer)).await?;
    assert_eq!(summary.open_invoices, 3);
    assert_eq!(summary.open_cents, 3000);
    assert_eq!(summary.overdue_invoices, 1);
    assert_eq!(summary.overdue_cents, 1000);
    Ok(())
}
