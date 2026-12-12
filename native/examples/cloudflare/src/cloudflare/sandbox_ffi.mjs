// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { DirectoryBackup, SandboxBackupError } from "@cloudflare/sandbox";
import { Result$Ok, Result$Error } from "../gleam.mjs";
import { Option$Some, Option$None } from "../../gleam_stdlib/gleam/option.mjs";
import { BackupError$BackupError } from "./sandbox.mjs";

const failure = error => Result$Error(BackupError$BackupError(
	SandboxBackupError.is(error) ? Option$Some(error.code) : Option$None(), String(error?.message)));
const settle = work => work.then(Result$Ok, failure);

export const directory_backup = (container, gateway, binding, prefix) =>
	new DirectoryBackup(container, gateway, { binding, prefix });
export const backup = (backups, dir, name, exclude) => settle(backups.backup({ dir, name, exclude: exclude.toArray() }));
export const restore = (backups, record) => settle(backups.restore(record).then(() => undefined));
export const delete_ = (backups, record) => settle(backups.delete(record).then(() => undefined));
export const record_id = record => record.id;
export const record_size = record => record.size;
