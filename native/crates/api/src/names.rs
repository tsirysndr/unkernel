// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::Result;
use sqlx::{Row, SqliteConnection, SqlitePool};

const ADJECTIVES: &[&str] = &[
    "agile", "amber", "bold", "bright", "brisk", "calm", "clever", "cosmic", "curious", "daring",
    "eager", "electric", "gentle", "golden", "happy", "keen", "kind", "lively", "lucid", "lucky",
    "mellow", "merry", "nimble", "patient", "placid", "quiet", "rapid", "silver", "steady",
    "swift", "vivid", "witty",
];
const NAMES: &[&str] = &[
    "agnesi",
    "allen",
    "archimedes",
    "babbage",
    "bell",
    "boole",
    "carson",
    "clarke",
    "curie",
    "darwin",
    "dijkstra",
    "euler",
    "faraday",
    "franklin",
    "galileo",
    "gauss",
    "hamilton",
    "hopper",
    "jackson",
    "johnson",
    "lamarr",
    "lovelace",
    "maxwell",
    "meitner",
    "newton",
    "noether",
    "raman",
    "ritchie",
    "shannon",
    "thompson",
    "turing",
    "wu",
];

pub async fn assign(db: &mut SqliteConnection, id: i64) -> Result<String> {
    let mut collisions = 0;
    loop {
        let bits = getrandom::u64()?;
        let mut name = format!(
            "{}_{}",
            ADJECTIVES[(bits as u16 as usize) % ADJECTIVES.len()],
            NAMES[((bits >> 16) as u16 as usize) % NAMES.len()]
        );
        if collisions >= 3 {
            name.push_str(&format!("_{:08x}", bits >> 32));
        }
        if sqlx::query("UPDATE OR IGNORE machines SET name=? WHERE id=?")
            .bind(&name)
            .bind(id)
            .execute(&mut *db)
            .await?
            .rows_affected()
            == 1
        {
            return Ok(name);
        }
        collisions += 1;
    }
}

pub async fn migrate(db: &SqlitePool) -> Result<()> {
    let mut tx = db.begin().await?;
    let columns = sqlx::query("PRAGMA table_info(machines)")
        .fetch_all(&mut *tx)
        .await?;
    if !columns
        .iter()
        .any(|row| row.get::<String, _>("name") == "name")
    {
        sqlx::query("ALTER TABLE machines ADD COLUMN name TEXT")
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("CREATE UNIQUE INDEX IF NOT EXISTS machines_name ON machines(name)")
        .execute(&mut *tx)
        .await?;
    for id in sqlx::query_scalar::<_, i64>("SELECT id FROM machines WHERE name IS NULL")
        .fetch_all(&mut *tx)
        .await?
    {
        assign(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(())
}
