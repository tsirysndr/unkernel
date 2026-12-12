// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Result$Ok, Result$Error } from "../gleam.mjs";
import { Option$isSome, Option$Some$0 } from "../../gleam_stdlib/gleam/option.mjs";

const value = option => Option$isSome(option) ? Option$Some$0(option) : null;

export const object = entries => Object.fromEntries(entries);
export const parse_json = text => JSON.parse(text);
export const merge = (first, second) => ({ ...first, ...second });
export const truthy = value => !!value;
export const same = (a, b) => a === b;
export const identity = value => value;
export const error_message = error => String(error?.message);
export const reject = message => Promise.reject(new Error(message));
export const number = option => Number(value(option));
export const number_or = (option, fallback) => Number(value(option)) || fallback;
export function safe_integer(option) {
	const number = Number(value(option));
	return Number.isSafeInteger(number) ? Result$Ok(number) : Result$Error(undefined);
}
export const length = text => text.length;
export const slice_from = (text, start) => text.slice(start);
export const now = () => Date.now();
export const random_uuid = () => crypto.randomUUID();
export const log = message => { console.log(message); };
export const log_error = message => { console.error(message); };
