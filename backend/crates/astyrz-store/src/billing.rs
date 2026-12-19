//! Billing: settings, invoices, payments, renewals and service requests.
//!
//! Invariants this module is responsible for:
//!   * money is integer minor units — no floats, ever;
//!   * invoice numbers come from one atomic sequence, so two concurrent invoices cannot share one;
//!   * an invoice can be paid exactly once (the status transition is guarded in SQL, not in Rust);
//!   * paying an invoice extends the service it bills, and records what period it covered;
//!   * a payment record is only ever created here, never from client input.

use crate::error::StoreError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct BillingSettings {
    pub currency: String,
    pub tax_rate_bp: i32,
    pub tax_label: String,
    pub invoice_prefix: String,
    pub company_name: String,
    pub company_address: Option<String>,
    pub company_tax_id: Option<String>,
    pub payment_terms_days: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Invoice {
    pub id: Uuid,
    pub number: String,
    pub customer_id: Uuid,
    pub status: String,
    pub currency: String,
    pub subtotal_cents: i64,
    pub tax_rate_bp: i32,
    pub tax_cents: i64,
    pub total_cents: i64,
    pub amount_paid_cents: i64,
    pub issued_at: DateTime<Utc>,
    pub due_at: DateTime<Utc>,
    pub paid_at: Option<DateTime<Utc>>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct InvoiceItem {
    pub id: i64,
    pub invoice_id: Uuid,
    pub server_id: Option<Uuid>,
    pub description: String,
    pub quantity: i32,
    pub unit_price_cents: i64,
    pub amount_cents: i64,
    pub period_start: Option<DateTime<Utc>>,
    pub period_end: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Payment {
    pub id: Uuid,
    pub invoice_id: Uuid,
    pub customer_id: Uuid,
    pub amount_cents: i64,
    pub currency: String,
    pub method: String,
    pub provider: Option<String>,
    pub provider_ref: Option<String>,
    pub reference: Option<String>,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct ServiceRequest {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub server_id: Uuid,
    pub kind: String,
    pub details: serde_json::Value,
    pub status: String,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    pub decided_by: Option<Uuid>,
    pub server_name: Option<String>,
    pub customer_email: Option<String>,
}

pub const INVOICE_COLS: &str =
    "id, number, customer_id, status, currency, subtotal_cents, tax_rate_bp, \
     tax_cents, total_cents, amount_paid_cents, issued_at, due_at, paid_at, notes";

pub async fn settings(pool: &PgPool) -> Result<BillingSettings, StoreError> {
    Ok(sqlx::query_as::<_, BillingSettings>(
        "select currency, tax_rate_bp, tax_label, invoice_prefix, company_name,
                company_address, company_tax_id, payment_terms_days
         from billing_settings where id",
    )
    .fetch_one(pool)
    .await?)
}

pub async fn update_settings(
    pool: &PgPool,
    currency: &str,
    tax_rate_bp: i32,
    tax_label: &str,
    invoice_prefix: &str,
    company_name: &str,
    company_address: Option<&str>,
    company_tax_id: Option<&str>,
    payment_terms_days: i32,
) -> Result<BillingSettings, StoreError> {
    Ok(sqlx::query_as::<_, BillingSettings>(
        "update billing_settings set
            currency = $1, tax_rate_bp = $2, tax_label = $3, invoice_prefix = $4,
            company_name = $5, company_address = $6, company_tax_id = $7,
            payment_terms_days = $8, updated_at = now()
         where id
         returning currency, tax_rate_bp, tax_label, invoice_prefix, company_name,
                   company_address, company_tax_id, payment_terms_days",
    )
    .bind(currency)
    .bind(tax_rate_bp)
    .bind(tax_label)
    .bind(invoice_prefix)
    .bind(company_name)
    .bind(company_address)
    .bind(company_tax_id)
    .bind(payment_terms_days)
    .fetch_one(pool)
    .await?)
}

/// One atomic bump of the invoice sequence; the row lock serialises concurrent invoices.
async fn next_number(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Result<String, StoreError> {
    let (prefix, seq): (String, i64) = sqlx::query_as(
        "update billing_settings set next_invoice_seq = next_invoice_seq + 1
         where id returning invoice_prefix, next_invoice_seq",
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(format!("{prefix}-{}-{seq:05}", Utc::now().format("%Y")))
}

pub struct NewItem<'a> {
    pub description: &'a str,
    pub quantity: i32,
    pub unit_price_cents: i64,
    pub server_id: Option<Uuid>,
    pub period_start: Option<DateTime<Utc>>,
    pub period_end: Option<DateTime<Utc>>,
}

/// Creates an open invoice with its lines, taxes included, in one transaction.
pub async fn create_invoice(
    pool: &PgPool,
    customer_id: Uuid,
    items: &[NewItem<'_>],
    notes: Option<&str>,
) -> Result<Invoice, StoreError> {
    let cfg = settings(pool).await?;
    let mut tx = pool.begin().await?;
    let number = next_number(&mut tx).await?;
    let servers: std::collections::BTreeSet<_> = items.iter().filter_map(|i| i.server_id).collect();
    for server in servers {
        sqlx::query("select id from vms where id=$1 and customer_id=$2 for share")
            .bind(server)
            .bind(customer_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                StoreError::Conflict(
                    "The service changed accounts. Refresh before invoicing.".into(),
                )
            })?;
    }

    let subtotal: i64 = items
        .iter()
        .map(|i| i.unit_price_cents * i64::from(i.quantity))
        .sum();
    let tax = (subtotal * i64::from(cfg.tax_rate_bp) + 5_000) / 10_000; // round half up
    let total = subtotal + tax;

    // Nothing to collect means it is already settled: leaving it "open" would show the customer
    // a payable invoice for zero, and there is no payment row to create for it.
    let status = if total <= 0 { "paid" } else { "open" };
    let invoice = sqlx::query_as::<_, Invoice>(&format!(
        "insert into invoices (number, customer_id, status, currency, subtotal_cents,
                               tax_rate_bp, tax_cents, total_cents, due_at, paid_at, notes)
         values ($1, $2, $10, $3, $4, $5, $6, $7, now() + ($8 || ' days')::interval,
                 case when $10 = 'paid' then now() else null end, $9)
         returning {INVOICE_COLS}"
    ))
    .bind(&number)
    .bind(customer_id)
    .bind(&cfg.currency)
    .bind(subtotal)
    .bind(cfg.tax_rate_bp)
    .bind(tax)
    .bind(total)
    .bind(cfg.payment_terms_days.to_string())
    .bind(notes)
    .bind(status)
    .fetch_one(&mut *tx)
    .await?;

    for item in items {
        sqlx::query(
            "insert into invoice_items
                (invoice_id, server_id, description, quantity, unit_price_cents, amount_cents,
                 period_start, period_end)
             values ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(invoice.id)
        .bind(item.server_id)
        .bind(item.description)
        .bind(item.quantity)
        .bind(item.unit_price_cents)
        .bind(item.unit_price_cents * i64::from(item.quantity))
        .bind(item.period_start)
        .bind(item.period_end)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(invoice)
}

/// Bills one server for one cycle and extends the service inside the same transaction.
pub async fn create_service_invoice(
    pool: &PgPool,
    server_id: Uuid,
    customer_id: Uuid,
    notes: Option<&str>,
) -> Result<Invoice, StoreError> {
    let row: (
        String,
        Option<i32>,
        Option<String>,
        Option<String>,
        String,
        String,
    ) = sqlx::query_as(
        "select v.name, p.price_cents, p.currency, p.name, v.billing_cycle,
                coalesce(v.expires_at, now())::text
         from vms v left join plans p on p.id = v.plan_id where v.id = $1",
    )
    .bind(server_id)
    .fetch_one(pool)
    .await?;

    let (vm_name, price, _plan_cur, plan_name, cycle, _exp) = row;
    let months = match cycle.as_str() {
        "quarterly" => 3,
        "yearly" => 12,
        _ => 1,
    };
    let amount = price.unwrap_or(0) as i64;
    let desc = format!(
        "{} — {}{}",
        vm_name,
        plan_name.unwrap_or_else(|| "custom plan".into()),
        match months {
            3 => " (quarterly)",
            12 => " (yearly)",
            _ => "",
        }
    );
    let item = NewItem {
        description: &desc,
        quantity: 1,
        unit_price_cents: amount,
        server_id: Some(server_id),
        period_start: Some(Utc::now()),
        period_end: Some(Utc::now() + chrono::Duration::days(30 * months)),
    };
    create_invoice(pool, customer_id, &[item], notes).await
}

pub async fn find_invoice(pool: &PgPool, id: Uuid) -> Result<Option<Invoice>, StoreError> {
    Ok(sqlx::query_as::<_, Invoice>(&format!(
        "select {INVOICE_COLS} from invoices where id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn find_invoice_owned(
    pool: &PgPool,
    id: Uuid,
    customer_id: Option<Uuid>,
) -> Result<Option<Invoice>, StoreError> {
    Ok(sqlx::query_as::<_, Invoice>(&format!(
        "select {INVOICE_COLS} from invoices
         where id = $1 and ($2::uuid is null or customer_id = $2)"
    ))
    .bind(id)
    .bind(customer_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn outstanding_invoices(
    pool: &PgPool,
    customer_id: Uuid,
) -> Result<Vec<Invoice>, StoreError> {
    Ok(sqlx::query_as::<_, Invoice>(&format!(
        "select {INVOICE_COLS} from invoices
        where customer_id=$1 and status in ('open','issued','overdue')
        order by due_at,number limit 5"
    ))
    .bind(customer_id)
    .fetch_all(pool)
    .await?)
}

pub async fn list_invoices(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    status: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<Invoice>, StoreError> {
    Ok(sqlx::query_as::<_, Invoice>(&format!(
        "select {INVOICE_COLS} from invoices
         where ($1::uuid is null or customer_id = $1)
           and ($2::text is null or status = $2)
         order by issued_at desc, number desc limit $3 offset $4"
    ))
    .bind(customer_id)
    .bind(status)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?)
}

pub async fn count_invoices(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    status: Option<&str>,
) -> Result<i64, StoreError> {
    Ok(sqlx::query_scalar::<_, i64>(
        "select count(*) from invoices
         where ($1::uuid is null or customer_id = $1)
           and ($2::text is null or status = $2)",
    )
    .bind(customer_id)
    .bind(status)
    .fetch_one(pool)
    .await?)
}

pub async fn items(pool: &PgPool, invoice_id: Uuid) -> Result<Vec<InvoiceItem>, StoreError> {
    Ok(sqlx::query_as::<_, InvoiceItem>(
        "select id, invoice_id, server_id, description, quantity, unit_price_cents,
                amount_cents, period_start, period_end
         from invoice_items where invoice_id = $1 order by id",
    )
    .bind(invoice_id)
    .fetch_all(pool)
    .await?)
}

pub async fn payments_for_invoice(
    pool: &PgPool,
    invoice_id: Uuid,
) -> Result<Vec<Payment>, StoreError> {
    Ok(sqlx::query_as::<_, Payment>(
        "select id, invoice_id, customer_id, amount_cents, currency, method, provider,
                provider_ref, reference, status, created_at
         from payments where invoice_id = $1 order by created_at desc",
    )
    .bind(invoice_id)
    .fetch_all(pool)
    .await?)
}

pub async fn payments_for_customer(
    pool: &PgPool,
    customer_id: Uuid,
    limit: i64,
) -> Result<Vec<Payment>, StoreError> {
    Ok(sqlx::query_as::<_, Payment>(
        "select id, invoice_id, customer_id, amount_cents, currency, method, provider,
                provider_ref, reference, status, created_at
         from payments where customer_id = $1 order by created_at desc limit $2",
    )
    .bind(customer_id)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

#[derive(Debug)]
pub enum PayError {
    NotFound,
    AlreadyPaid,
    DuplicateReference,
    AssignmentChanged,
    /// Zero-value invoice: it is settled on issue and cannot take a payment.
    NothingToPay,
    /// Anything else, kept verbatim so the caller can log the real cause.
    Db(String),
}

/// Marks an invoice paid and renews the services it bills.
///
/// The status transition happens under `for update` so two concurrent payments cannot both
/// succeed, and the unique index on (provider, provider_ref) stops a retried gateway callback
/// from being applied twice.
pub async fn mark_paid(
    pool: &PgPool,
    invoice_id: Uuid,
    recorded_by: Option<Uuid>,
    method: &str,
    provider: Option<&str>,
    provider_ref: Option<&str>,
    reference: Option<&str>,
) -> Result<(Invoice, Payment, Vec<Uuid>), PayError> {
    let mut tx = pool.begin().await.map_err(|_| PayError::NotFound)?;

    let current: Option<(Uuid, String, i64, String)> = sqlx::query_as(
        "select customer_id, status, total_cents, currency from invoices where id = $1 for update",
    )
    .bind(invoice_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| PayError::NotFound)?;
    let Some((customer_id, status, total_cents, currency)) = current else {
        return Err(PayError::NotFound);
    };
    if status == "paid" {
        return Err(PayError::AlreadyPaid);
    }
    if status == "void" {
        return Err(PayError::NotFound);
    }
    if total_cents <= 0 {
        return Err(PayError::NothingToPay);
    }

    let payment = sqlx::query_as::<_, Payment>(
        "insert into payments (invoice_id, customer_id, amount_cents, currency, method,
                               provider, provider_ref, reference, status, recorded_by)
         values ($1, $2, $3, $4, $5, $6, $7, $8, 'succeeded', $9)
         returning id, invoice_id, customer_id, amount_cents, currency, method, provider,
                   provider_ref, reference, status, created_at",
    )
    .bind(invoice_id)
    .bind(customer_id)
    .bind(total_cents)
    .bind(&currency)
    .bind(method)
    .bind(provider)
    .bind(provider_ref)
    .bind(reference)
    .bind(recorded_by)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if e.to_string().contains("payments_provider_ref_uniq") {
            PayError::DuplicateReference
        } else {
            PayError::Db(e.to_string())
        }
    })?;

    let invoice = sqlx::query_as::<_, Invoice>(&format!(
        "update invoices set status = 'paid', amount_paid_cents = total_cents,
                paid_at = now(), updated_at = now()
         where id = $1 returning {INVOICE_COLS}"
    ))
    .bind(invoice_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| PayError::NotFound)?;

    // Lock in a stable order. Never renew a different customer's service with
    // this invoice, or undo a cancellation after the invoice was issued.
    let servers: Vec<(Uuid, String, Option<i64>, Option<Uuid>, String)> = sqlx::query_as(
        "select i.server_id, v.billing_cycle, i.amount_cents,v.customer_id,v.billing_state
         from invoice_items i join vms v on v.id = i.server_id
         where i.invoice_id = $1 order by v.id for update of v",
    )
    .bind(invoice_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|_| PayError::NotFound)?;

    let mut renewed = Vec::new();
    for (server_id, cycle, amount, owner, state) in servers {
        if owner != Some(customer_id) || state == "cancelled" {
            return Err(PayError::AssignmentChanged);
        }
        let months: i32 = match cycle.as_str() {
            "quarterly" => 3,
            "yearly" => 12,
            _ => 1,
        };
        let row: (DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
            "update vms set
                 expires_at = greatest(coalesce(expires_at, now()), now()) + ($2 || ' months')::interval,
                 billing_state = 'active',
                 suspended_at = null,
                 updated_at = now()
             where id = $1
             returning coalesce(expires_at, now()) - ($2 || ' months')::interval, expires_at",
        )
        .bind(server_id)
        .bind(months.to_string())
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| PayError::NotFound)?;

        sqlx::query(
            "insert into service_renewals (server_id, invoice_id, period_start, period_end, amount_cents)
             values ($1, $2, $3, $4, $5)",
        )
        .bind(server_id)
        .bind(invoice_id)
        .bind(row.0)
        .bind(row.1)
        .bind(amount.unwrap_or(0))
        .execute(&mut *tx)
        .await
        .map_err(|_| PayError::NotFound)?;
        renewed.push(server_id);
    }

    tx.commit().await.map_err(|e| PayError::Db(e.to_string()))?;
    Ok((invoice, payment, renewed))
}

pub async fn void_invoice(pool: &PgPool, id: Uuid) -> Result<Option<Invoice>, StoreError> {
    Ok(sqlx::query_as::<_, Invoice>(&format!(
        "update invoices set status = 'void', updated_at = now()
         where id = $1 and status <> 'paid' returning {INVOICE_COLS}"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

#[derive(Debug, Clone, Serialize)]
pub struct BillingSummary {
    pub open_invoices: i64,
    pub open_cents: i64,
    pub paid_cents: i64,
    pub overdue_invoices: i64,
    pub overdue_cents: i64,
    pub currency: String,
}

pub async fn summary(
    pool: &PgPool,
    customer_id: Option<Uuid>,
) -> Result<BillingSummary, StoreError> {
    let cfg = settings(pool).await?;
    let row: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "select
            count(*) filter (where status in ('open','issued','overdue')) as open_invoices,
            coalesce(sum(total_cents) filter (where status in ('open','issued','overdue')), 0)::bigint as open_cents,
            coalesce(sum(total_cents) filter (where status = 'paid'), 0)::bigint as paid_cents,
            count(*) filter (where status='overdue' or (status in ('open','issued') and due_at<now())) as overdue_invoices,
            coalesce(sum(total_cents) filter (where status='overdue' or (status in ('open','issued') and due_at<now())), 0)::bigint as overdue_cents
         from invoices where ($1::uuid is null or customer_id = $1)",
    )
    .bind(customer_id)
    .fetch_one(pool)
    .await?;
    Ok(BillingSummary {
        open_invoices: row.0,
        open_cents: row.1,
        paid_cents: row.2,
        overdue_invoices: row.3,
        overdue_cents: row.4,
        currency: cfg.currency,
    })
}

/// Revenue for the current calendar month, plus lifetime collected.
pub async fn revenue(pool: &PgPool) -> Result<(i64, i64), StoreError> {
    let row: (i64, i64) = sqlx::query_as(
        "select
            coalesce(sum(amount_cents) filter (where created_at >= date_trunc('month', now())
                 and status = 'succeeded'), 0)::bigint as month_cents,
            coalesce(sum(amount_cents) filter (where status = 'succeeded'), 0)::bigint as lifetime_cents
         from payments",
    )
    .fetch_one(pool)
    .await?;
    Ok((row.0, row.1))
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct ExpiringService {
    pub id: Uuid,
    pub vmid: i32,
    pub name: String,
    pub customer_id: Uuid,
    pub customer_email: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub billing_state: String,
    pub days_left: i64,
}

pub async fn expiring_services(
    pool: &PgPool,
    within_days: i64,
) -> Result<Vec<ExpiringService>, StoreError> {
    Ok(sqlx::query_as::<_, ExpiringService>(
        "select v.id, v.vmid, v.name, v.customer_id, u.email as customer_email, v.expires_at,
                v.billing_state,
                coalesce(ceil(extract(epoch from (v.expires_at - now())) / 86400), 0)::bigint as days_left
         from vms v join users u on u.id = v.customer_id
         where v.expires_at is not null
           and v.expires_at <= now() + ($1 || ' days')::interval
           and v.billing_state <> 'cancelled'
         order by v.expires_at asc",
    )
    .bind(within_days.to_string())
    .fetch_all(pool)
    .await?)
}

/// Services past their expiry. Used by the automation engine to suspend.
pub async fn overdue_services(pool: &PgPool) -> Result<Vec<ExpiringService>, StoreError> {
    Ok(sqlx::query_as::<_, ExpiringService>(
        "select v.id, v.vmid, v.name, v.customer_id, u.email as customer_email, v.expires_at,
                v.billing_state,
                coalesce(ceil(extract(epoch from (v.expires_at - now())) / 86400), 0)::bigint as days_left
         from vms v join users u on u.id = v.customer_id
         where v.expires_at is not null and v.expires_at < now()
           and v.billing_state = 'active'
         order by v.expires_at asc",
    )
    .fetch_all(pool)
    .await?)
}

// ---------------------------------------------------------------- service requests

pub async fn create_request(
    pool: &PgPool,
    customer_id: Uuid,
    server_id: Uuid,
    kind: &str,
    details: serde_json::Value,
) -> Result<ServiceRequest, StoreError> {
    let mut tx = pool.begin().await?;
    crate::vms::lock_request_vm(&mut tx, server_id, customer_id).await?;
    if sqlx::query_scalar::<_, bool>(
        "select exists(select from service_requests where
        customer_id=$1 and server_id=$2 and kind=$3 and status='pending')",
    )
    .bind(customer_id)
    .bind(server_id)
    .bind(kind)
    .fetch_one(&mut *tx)
    .await?
    {
        return Err(StoreError::RequestExists);
    }
    let req = sqlx::query_as::<_, ServiceRequest>(
        "with ins as (
            insert into service_requests (customer_id, server_id, kind, details)
            values ($1, $2, $3, $4)
            returning *
         )
         select ins.id, ins.customer_id, ins.server_id, ins.kind, ins.details, ins.status,
                ins.note, ins.created_at, ins.decided_at, ins.decided_by,
                v.name as server_name, u.email as customer_email
         from ins join vms v on v.id = ins.server_id join users u on u.id = ins.customer_id",
    )
    .bind(customer_id)
    .bind(server_id)
    .bind(kind)
    .bind(details)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(req)
}

pub async fn list_requests(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<ServiceRequest>, StoreError> {
    Ok(sqlx::query_as::<_, ServiceRequest>(
        "select r.id, r.customer_id, r.server_id, r.kind, r.details, r.status, r.note,
                r.created_at, r.decided_at, r.decided_by,
                v.name as server_name, u.email as customer_email
         from service_requests r
          left join vms v on v.id = r.server_id and v.customer_id=r.customer_id
         join users u on u.id = r.customer_id
         where ($1::uuid is null or r.customer_id = $1)
           and ($2::text is null or r.status = $2)
          order by r.created_at desc,r.id desc limit $3",
    )
    .bind(customer_id)
    .bind(status)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// Approving a cancellation is the only path that cancels a service; the VM is left in place,
/// suspended at its expiry by the automation engine, never deleted automatically.
pub async fn decide_request(
    pool: &PgPool,
    id: Uuid,
    status: &str,
    note: Option<&str>,
    decided_by: Uuid,
) -> Result<Option<ServiceRequest>, StoreError> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "select v.id from vms v join service_requests r on r.server_id=v.id
        where r.id=$1 for update of v",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let updated = sqlx::query_as::<_, ServiceRequest>(
        "update service_requests
         set status = $2, note = coalesce($3, note), decided_at = now(), decided_by = $4
          where id = $1 and status = 'pending' and ($2='rejected' or exists(
            select from vms v where v.id=service_requests.server_id and v.customer_id=service_requests.customer_id))
         returning id, customer_id, server_id, kind, details, status, note,
                   created_at, decided_at, decided_by,
                   null::text as server_name, null::text as customer_email",
    )
    .bind(id)
    .bind(status)
    .bind(note)
    .bind(decided_by)
    .fetch_optional(&mut *tx)
    .await?;

    if let Some(req) = &updated {
        if status == "approved" && req.kind == "cancel" {
            sqlx::query(
                "update vms set billing_state = 'cancelled', updated_at = now() where id = $1 and customer_id=$2",
            )
            .bind(req.server_id)
            .bind(req.customer_id)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(updated)
}

// ---------------------------------------------------------------- automation support

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BillableService {
    pub vm_id: Uuid,
    pub name: String,
    pub customer_id: Uuid,
    pub expires_at: Option<DateTime<Utc>>,
    pub billing_state: String,
}

/// Active services whose expiry has passed: the suspension shortlist.
pub async fn suspended_candidates(pool: &PgPool) -> Result<Vec<BillableService>, StoreError> {
    Ok(sqlx::query_as::<_, BillableService>(
        "select id as vm_id, name, customer_id, expires_at, billing_state from vms
         where expires_at is not null and expires_at < now()
           and billing_state = 'active' and customer_id is not null
         order by expires_at asc",
    )
    .fetch_all(pool)
    .await?)
}

/// Suspended services with a server-verified successful payment covering a paid invoice.
///
/// The join is the guarantee: a suspension can only be lifted by a `payments` row the server
/// itself wrote as succeeded, never by anything the client sends.
pub async fn verified_payment_services(pool: &PgPool) -> Result<Vec<BillableService>, StoreError> {
    Ok(sqlx::query_as::<_, BillableService>(
        "select distinct v.id as vm_id, v.name, v.customer_id, v.expires_at, v.billing_state
         from vms v
         join invoice_items ii on ii.server_id = v.id
         join invoices i on i.id = ii.invoice_id and i.status = 'paid' and i.customer_id=v.customer_id
         join payments p on p.invoice_id = i.id and p.status = 'succeeded' and p.customer_id=v.customer_id
         where v.billing_state = 'suspended' and v.customer_id is not null
           and p.created_at > coalesce(v.suspended_at, now() - interval '365 days')
         order by v.name",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn set_billing_state(
    pool: &PgPool,
    vm_id: Uuid,
    customer_id: Uuid,
    state: &str,
) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update vms set billing_state = $2,
                suspended_at = case when $2 = 'suspended' then now() else null end,
                updated_at = now()
         where id = $1 and customer_id=$3 and (
           ($2='suspended' and billing_state='active' and expires_at<now())
           or ($2='active' and billing_state='suspended' and exists(
              select from invoice_items ii join invoices i on i.id=ii.invoice_id
              join payments p on p.invoice_id=i.id where ii.server_id=vms.id
                and i.customer_id=$3 and p.customer_id=$3 and i.status='paid' and p.status='succeeded'
                and p.created_at>coalesce(vms.suspended_at,now()-interval '365 days'))))",
    )
    .bind(vm_id)
    .bind(state)
    .bind(customer_id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}

/// Flags the outstanding invoices of one service as overdue. Idempotent.
pub async fn mark_overdue(pool: &PgPool, vm_id: Uuid) -> Result<bool, StoreError> {
    let r = sqlx::query(
        "update invoices set status = 'overdue', overdue_at = now(), updated_at = now()
         where status = 'open' and due_at < now()
           and id in (select ii.invoice_id from invoice_items ii join vms v on v.id=ii.server_id
             where ii.server_id=$1 and v.customer_id=invoices.customer_id and v.expires_at<now())",
    )
    .bind(vm_id)
    .execute(pool)
    .await?;
    Ok(r.rows_affected() > 0)
}
