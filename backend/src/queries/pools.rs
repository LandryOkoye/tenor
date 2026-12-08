use tokio_postgres::Client;
use uuid::Uuid;

use crate::domain::{PoolSummary, Side};

const SELECT_POOLS: &str = "SELECT t.id, t.slug, t.title, t.description,
        COALESCE(t.created_by, ''), t.created_at, l.market_id, l.side,
        COALESCE(m.title, l.market_id), m.phase, v.status
    FROM basket_templates t
    JOIN basket_legs l ON l.template_id = t.id
    LEFT JOIN markets m ON m.id = l.market_id
    JOIN vault_baskets v ON v.template_id = t.id
    WHERE t.is_pool = TRUE";

fn summary(row: &tokio_postgres::Row) -> PoolSummary {
    let vault_status: String = row.get(10);
    let phase: Option<String> = row.get(9);
    PoolSummary {
        id: row.get(0),
        slug: row.get(1),
        title: row.get(2),
        market_id: row.get(6),
        market_title: row.get(8),
        side: if row.get::<_, String>(7) == "yes" {
            Side::Yes
        } else {
            Side::No
        },
        status: if vault_status == "live" && phase.as_deref() != Some("primary") {
            "closed".into()
        } else {
            vault_status
        },
        creator_wallet: row.get(4),
        created_at: row.get(5),
    }
}

pub async fn list(client: &Client) -> Result<Vec<PoolSummary>, tokio_postgres::Error> {
    let rows = client
        .query(&format!("{SELECT_POOLS} ORDER BY t.created_at DESC"), &[])
        .await?;
    Ok(rows.iter().map(summary).collect())
}

pub async fn get_by_slug(
    client: &Client,
    slug: &str,
) -> Result<Option<(PoolSummary, String)>, tokio_postgres::Error> {
    let sql = format!("{SELECT_POOLS} AND t.slug = $1");
    Ok(client.query_opt(&sql, &[&slug]).await?.map(|r| {
        let description: String = r.get(3);
        (summary(&r), description)
    }))
}

pub async fn create(
    client: &mut deadpool_postgres::Client,
    slug: &str,
    title: &str,
    market_id: &str,
    side: Side,
    creator_wallet: &str,
) -> Result<Uuid, tokio_postgres::Error> {
    crate::queries::baskets::create_pool_template(
        client,
        crate::queries::baskets::NewPoolTemplate {
            slug,
            title,
            description: "A shared position in one prediction market.",
            category: None,
            created_by: creator_wallet,
            market_id,
            side,
        },
    )
    .await
}
