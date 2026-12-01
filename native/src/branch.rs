// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use anyhow::{Context, Result, ensure};
use clap::Args;
use std::path::PathBuf;

#[derive(Args)]
pub struct Branch {
    /// Running managed machine ID.
    #[arg(required_unless_present = "socket", conflicts_with = "socket")]
    id: Option<String>,
    /// Machine API base URL. Authentication uses UNKERNEL_API_TOKEN.
    #[arg(long, default_value = "http://127.0.0.1:7781")]
    api: String,
    /// Live branch socket printed by a standalone boot --branchable.
    #[arg(long, requires = "output")]
    socket: Option<PathBuf>,
    /// Write the standalone branch checkpoint to this new file.
    #[arg(long, requires = "socket")]
    output: Option<PathBuf>,
}
impl Branch {
    pub async fn run(self) -> Result<()> {
        if let (Some(socket), Some(output)) = (self.socket, self.output) {
            unkernel_client::branch::capture(&socket, &output).await?;
            println!("{}", output.display());
            return Ok(());
        }
        let id = self.id.context("expected a machine ID")?;
        crate::managed::validate_selector(&id)?;
        let token = std::env::var("UNKERNEL_API_TOKEN")
            .context("set UNKERNEL_API_TOKEN to the machine API bearer token")?;
        let url = format!("{}/v1/machines/{id}/branch", self.api.trim_end_matches('/'));
        tokio::task::spawn_blocking(move || -> Result<()> {
            let agent = ureq::Agent::config_builder()
                .max_redirects(0)
                .http_status_as_error(false)
                .build()
                .new_agent();
            let mut response = agent
                .post(url)
                .header("Authorization", format!("Bearer {token}"))
                .send_empty()?;
            let status = response.status();
            let body = response.body_mut().read_to_string()?;
            ensure!(
                status.as_u16() == 201,
                "branch request returned {status}: {body}"
            );
            println!("{body}");
            Ok(())
        })
        .await??;
        Ok(())
    }
}
