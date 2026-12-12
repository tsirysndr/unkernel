// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Option$Some, Option$None } from "../../gleam_stdlib/gleam/option.mjs";

const option = value => value === null || value === undefined ? Option$None() : Option$Some(value);

export const bucket = (env, name) => env[name];
export const get = (bucket, key) => bucket.get(key).then(option);
export const head = (bucket, key) => bucket.head(key).then(option);
export const put = (bucket, key, text) => bucket.put(key, text).then(() => undefined);
export const delete_ = (bucket, key) => bucket.delete(key);
export const body = object => object.body;
export const size = object => object.size;
