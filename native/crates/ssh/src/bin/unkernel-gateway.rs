// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Run the unkernel SSH gateway and cluster coordinator")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    SshServer(unkernel_ssh::Options),
    Join(unkernel_ssh::Join),
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::SshServer(options) => unkernel_ssh::serve(options).await,
        Command::Join(options) => options.run().await,
    }
}
