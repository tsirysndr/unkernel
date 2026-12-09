%% SPDX-License-Identifier: GPL-2.0-or-later
%% Copyright (C) 2026 Tsiry Sandratraina
-module(unkernel_sdk_core).
-export([client/2, request/4, segment/1, open_pty/4, pty_send/2, pty_resize/3, pty_receive/2, pty_close/1]).

-define(ROOT, <<"/v1/workspaces/sdk/sandboxes">>).

client(Key, BaseUrl) ->
    #{scheme := Scheme, host := Host} = Uri = uri_string:parse(BaseUrl),
    false = maps:is_key(userinfo, Uri),
    {Transport, DefaultPort} = case Scheme of
        <<"https">> -> {tls, 443};
        <<"http">> -> {tcp, 80}
    end,
    {Transport, binary_to_list(Host), maps:get(port, Uri, DefaultPort), Key}.

segment(Text) -> uri_string:quote(Text).

connect({Transport, Host, Port, Key}) ->
    {ok, _} = application:ensure_all_started(gun),
    Tls = [{verify, verify_peer}, {cacerts, public_key:cacerts_get()},
           {customize_hostname_check, [{match_fun, public_key:pkix_verify_hostname_match_fun(https)}]}],
    Opts = #{transport => Transport, tls_opts => Tls, protocols => [http], retry => 0},
    case gun:open(Host, Port, Opts) of
        {ok, Conn} ->
            case gun:await_up(Conn, 15000) of
                {ok, http} -> {ok, Conn, [{<<"authorization">>, <<"Bearer ", Key/binary>>}]};
                _ -> gun:close(Conn), {error, {transport, <<"Unable to connect to gateway">>}}
            end;
        {error, _} -> {error, {transport, <<"Unable to connect to gateway">>}}
    end.

request(Client, Method, Suffix, Json) ->
    case connect(Client) of
        {ok, Conn, Auth} ->
            Path = <<?ROOT/binary, Suffix/binary>>,
            try
                {Headers, Body} = case Json of
                    <<>> -> {Auth, <<>>};
                    _ -> {[{<<"content-type">>, <<"application/json">>} | Auth], Json}
                end,
                Ref = gun:request(Conn, Method, Path, Headers, Body),
                case gun:await(Conn, Ref, 135000) of
                    {response, fin, Status, _} when Status >= 200, Status < 300 -> {ok, <<"null">>};
                    {response, nofin, Status, _} when Status >= 200, Status < 300 ->
                        case gun:await_body(Conn, Ref, 15000) of
                            {ok, Data} -> {ok, Data};
                            _ -> {error, {transport, <<"Gateway response ended early">>}}
                        end;
                    {response, _, Status, _} -> {error, {http, Status}};
                    _ -> {error, {transport, <<"Gateway request failed">>}}
                end
            after gun:close(Conn) end;
        Error -> Error
    end.

open_pty(Client, Key, Cols, Rows) ->
    case connect(Client) of
        {ok, Conn, Auth} ->
            Query = uri_string:compose_query([{<<"cols">>, integer_to_binary(Cols)}, {<<"rows">>, integer_to_binary(Rows)}]),
            Id = segment(Key),
            Ref = gun:ws_upgrade(Conn, <<?ROOT/binary, "/", Id/binary, "/pty?", Query/binary>>, Auth,
                                 #{protocols => [{<<"kwtty">>, gun_ws_h}]}),
            case gun:await(Conn, Ref, 20000) of
                {upgrade, _, _} -> {ok, {Conn, Ref}};
                {response, _, Status, _} -> gun:close(Conn), {error, {http, Status}};
                _ -> gun:close(Conn), {error, {transport, <<"PTY upgrade failed">>}}
            end;
        Error -> Error
    end.

pty_send({Conn, Ref}, Bytes) -> gun:ws_send(Conn, Ref, {binary, Bytes}), nil.

pty_resize({Conn, Ref}, Cols, Rows) ->
    gun:ws_send(Conn, Ref, {text, json:encode(#{cols => Cols, rows => Rows})}),
    nil.

pty_receive({Conn, Ref}, Timeout) ->
    case gun:await(Conn, Ref, Timeout) of
        {ws, {binary, Bytes}} -> {ok, {output, Bytes}};
        {ws, {text, Message}} -> {ok, {control, Message}};
        {ws, close} -> {ok, {closed, 1005, <<>>}};
        {ws, {close, Code, Reason}} -> {ok, {closed, Code, Reason}};
        {error, timeout} -> {error, {transport, <<"No PTY frame before timeout">>}};
        _ -> {error, {transport, <<"PTY disconnected">>}}
    end.

pty_close({Conn, Ref}) ->
    gun:ws_send(Conn, Ref, close),
    gun:shutdown(Conn),
    nil.
