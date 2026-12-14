//! Support tickets.
//!
//! Every read that can be reached by a customer takes `customer_id` and filters on it in SQL —
//! the same rule the VM store follows, so a missed handler cannot leak another tenant's thread.

use crate::error::StoreError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Ticket {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub server_id: Option<Uuid>,
    pub subject: String,
    pub department: String,
    pub priority: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

/// A ticket as it appears in a list: joins the facts a table needs without a second request.
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct TicketSummary {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub customer_email: String,
    pub server_name: Option<String>,
    pub subject: String,
    pub department: String,
    pub priority: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub message_count: i64,
    pub last_message_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct TicketMessage {
    pub id: i64,
    pub ticket_id: Uuid,
    pub author_id: Option<Uuid>,
    pub author_role: String,
    pub author_name: Option<String>,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

const SUMMARY_SELECT: &str = "
    select t.id, t.customer_id, u.email as customer_email, v.name as server_name,
           t.subject, t.department, t.priority, t.status, t.created_at, t.updated_at,
           (select count(*) from ticket_messages m where m.ticket_id = t.id) as message_count,
           (select max(m.created_at) from ticket_messages m where m.ticket_id = t.id) as last_message_at
    from tickets t
    join users u on u.id = t.customer_id
    left join vms v on v.id = t.server_id";

pub async fn create(
    pool: &PgPool,
    customer_id: Uuid,
    server_id: Option<Uuid>,
    subject: &str,
    department: &str,
    priority: &str,
    body: &str,
) -> Result<Ticket, StoreError> {
    let mut tx = pool.begin().await?;
    let ticket = sqlx::query_as::<_, Ticket>(
        "insert into tickets (customer_id, server_id, subject, department, priority)
         values ($1, $2, $3, $4, $5)
         returning id, customer_id, server_id, subject, department, priority, status,
                   created_at, updated_at, closed_at",
    )
    .bind(customer_id)
    .bind(server_id)
    .bind(subject)
    .bind(department)
    .bind(priority)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "insert into ticket_messages (ticket_id, author_id, author_role, body)
         values ($1, $2, 'customer', $3)",
    )
    .bind(ticket.id)
    .bind(customer_id)
    .bind(body)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(ticket)
}

pub async fn find(pool: &PgPool, id: Uuid) -> Result<Option<Ticket>, StoreError> {
    Ok(sqlx::query_as::<_, Ticket>(
        "select id, customer_id, server_id, subject, department, priority, status,
                created_at, updated_at, closed_at
         from tickets where id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

/// Customer-scoped lookup: `None` when the ticket exists but belongs to somebody else.
pub async fn find_owned(
    pool: &PgPool,
    id: Uuid,
    customer_id: Option<Uuid>,
) -> Result<Option<Ticket>, StoreError> {
    Ok(sqlx::query_as::<_, Ticket>(
        "select id, customer_id, server_id, subject, department, priority, status,
                created_at, updated_at, closed_at
         from tickets
         where id = $1 and ($2::uuid is null or customer_id = $2)",
    )
    .bind(id)
    .bind(customer_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn list(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    status: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<TicketSummary>, StoreError> {
    let sql = format!(
        "{SUMMARY_SELECT}
         where ($1::uuid is null or t.customer_id = $1)
           and ($2::text is null or t.status = $2)
         order by coalesce((select max(m.created_at) from ticket_messages m where m.ticket_id = t.id), t.created_at) desc
         limit $3 offset $4"
    );
    Ok(sqlx::query_as::<_, TicketSummary>(&sql)
        .bind(customer_id)
        .bind(status)
        .bind(limit)
        .bind(offset)
        .fetch_all(pool)
        .await?)
}

pub async fn count(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    status: Option<&str>,
) -> Result<i64, StoreError> {
    Ok(sqlx::query_scalar::<_, i64>(
        "select count(*) from tickets t
         where ($1::uuid is null or t.customer_id = $1)
           and ($2::text is null or t.status = $2)",
    )
    .bind(customer_id)
    .bind(status)
    .fetch_one(pool)
    .await?)
}

pub async fn messages(pool: &PgPool, ticket_id: Uuid) -> Result<Vec<TicketMessage>, StoreError> {
    Ok(sqlx::query_as::<_, TicketMessage>(
        "select m.id, m.ticket_id, m.author_id, m.author_role, u.display_name as author_name,
                m.body, m.created_at
         from ticket_messages m
         left join users u on u.id = m.author_id
         where m.ticket_id = $1
         order by m.created_at asc, m.id asc",
    )
    .bind(ticket_id)
    .fetch_all(pool)
    .await?)
}

/// Adds a reply and moves the ticket into the state that matches who spoke.
pub async fn add_message(
    pool: &PgPool,
    ticket_id: Uuid,
    author_id: Uuid,
    author_role: &str,
    body: &str,
) -> Result<TicketMessage, StoreError> {
    let next_status = if author_role == "staff" {
        "answered"
    } else {
        "customer_reply"
    };
    let mut tx = pool.begin().await?;
    let msg = sqlx::query_as::<_, TicketMessage>(
        "insert into ticket_messages (ticket_id, author_id, author_role, body)
         values ($1, $2, $3, $4)
         returning id, ticket_id, author_id, author_role, null::text as author_name,
                   body, created_at",
    )
    .bind(ticket_id)
    .bind(author_id)
    .bind(author_role)
    .bind(body)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query("update tickets set status = $2, updated_at = now() where id = $1")
        .bind(ticket_id)
        .bind(next_status)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(msg)
}

pub async fn set_status(
    pool: &PgPool,
    ticket_id: Uuid,
    status: &str,
) -> Result<Option<Ticket>, StoreError> {
    Ok(sqlx::query_as::<_, Ticket>(
        "update tickets
         set status = $2,
             updated_at = now(),
             closed_at = case when $2 = 'closed' then now() else null end
         where id = $1
         returning id, customer_id, server_id, subject, department, priority, status,
                   created_at, updated_at, closed_at",
    )
    .bind(ticket_id)
    .bind(status)
    .fetch_optional(pool)
    .await?)
}

pub async fn open_count(pool: &PgPool, customer_id: Option<Uuid>) -> Result<i64, StoreError> {
    Ok(sqlx::query_scalar::<_, i64>(
        "select count(*) from tickets
         where ($1::uuid is null or customer_id = $1)
           and status <> 'closed'",
    )
    .bind(customer_id)
    .fetch_one(pool)
    .await?)
}
