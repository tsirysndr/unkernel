// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { toList } from "../gleam.mjs";
import { Option$Some, Option$None } from "../../gleam_stdlib/gleam/option.mjs";

const option = value => value === null || value === undefined ? Option$None() : Option$Some(value);

export const storage = state => state.storage;
export const id = state => state.id.toString();
export const wait_until = (state, work) => { state.waitUntil(work); };
export const export_ = (state, name) => state.exports[name];
export { export_ as export };
export const get = (storage, key) => storage.get(key).then(option);
export const put = (storage, key, value) => storage.put(key, value);
export const delete_ = (storage, key) => storage.delete(key).then(() => undefined);
export { delete_ as delete };
export const delete_many = (storage, keys) => storage.delete(keys.toArray()).then(() => undefined);
export const delete_all = storage => storage.deleteAll();
export const get_alarm = storage => storage.getAlarm().then(option);
export const set_alarm = (storage, time) => storage.setAlarm(time);
export const sql = storage => storage.sql;
export const exec = (sql, query, bindings) => sql.exec(query, ...bindings.toArray());
export const to_array = cursor => toList(cursor.toArray());
export const one = cursor => cursor.one();
export const namespace = (env, name) => env[name];
export const get_by_name = (namespace, name) => namespace.getByName(name);
export const stub_fetch = (stub, request) => stub.fetch(request);
export const call = (stub, method, args) => stub[method](...args.toArray());
