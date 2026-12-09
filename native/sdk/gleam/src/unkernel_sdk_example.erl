%% SPDX-License-Identifier: GPL-2.0-or-later
%% Copyright (C) 2026 Tsiry Sandratraina
-module(unkernel_sdk_example).
-export([api_key/0, arguments/0, raw_stdout/0, write_bytes/1]).
api_key() ->
    case os:getenv("UNKERNEL_API_KEY") of
        false -> error(missing_unkernel_api_key);
        Key -> unicode:characters_to_binary(Key)
    end.
arguments() -> [unicode:characters_to_binary(A) || A <- init:get_plain_arguments()].
raw_stdout() ->
    ok = io:setopts(standard_io, [{encoding, latin1}]),
    nil.
write_bytes(Bytes) ->
    ok = file:write(standard_io, Bytes),
    nil.
