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
           m.message_count, m.last_message_at";
const SUMMARY_FROM: &str = "from tickets t
    join users u on u.id = t.customer_id
    left join vms v on v.id = t.server_id and v.customer_id=t.customer_id";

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

pub async fn page(
    pool: &PgPool,
    customer_id: Option<Uuid>,
    status: Option<&str>,
    term: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<(Vec<TicketSummary>, i64), StoreError> {
    const FILTER: &str = "where ($1::uuid is null or t.customer_id=$1)
        and ($2::text is null or t.status=$2)
        and ($3::text is null or strpos(lower(t.subject),lower($3))>0
            or strpos(lower(u.email),lower($3))>0 or strpos(lower(v.name),lower($3))>0
            or t.id::text=lower($3))";
    let sql = format!(
        "{SUMMARY_SELECT} {SUMMARY_FROM}
         cross join lateral (select count(*) as message_count,max(created_at) as last_message_at
            from ticket_messages where ticket_id=t.id) m
         {FILTER} order by coalesce(m.last_message_at,t.created_at) desc,t.id desc
         limit $4 offset $5"
    );
    let rows = sqlx::query_as::<_, TicketSummary>(&sql)
        .bind(customer_id)
        .bind(status)
        .bind(term)
        .bind(limit)
        .bind(offset)
        .fetch_all(pool)
        .await?;
    let count = sqlx::query_scalar::<_, i64>(&format!("select count(*) {SUMMARY_FROM} {FILTER}"))
        .bind(customer_id)
        .bind(status)
        .bind(term)
        .fetch_one(pool)
        .await?;
    Ok((rows, count))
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
    // Serialize the customer reply with staff closure. An earlier HTTP check
    // cannot prevent a concurrent close between validation and insertion.
    let status =
        sqlx::query_scalar::<_, String>("select status from tickets where id=$1 for update")
            .bind(ticket_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| StoreError::not_found("ticket"))?;
    if status == "closed" && author_role != "staff" {
        return Err(StoreError::Conflict("This ticket has been closed.".into()));
    }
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

    sqlx::query("update tickets set status = $2, closed_at=null, updated_at = now() where id = $1")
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
