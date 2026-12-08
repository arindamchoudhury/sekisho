-- What signing a person in to an MCP server needs besides 0017.

-- A refresh or revocation names the resource and authenticates as the
-- sign-in did.
alter table mcp_connections add column resource text;
alter table mcp_connections add column secret_in_body boolean not null default false;
alter table mcp_revocations add column resource text not null default '';
alter table mcp_revocations add column secret_in_body boolean not null default false;
alter table mcp_revocations add column allow_private boolean not null default false;

-- The checked metadata a flow's answer is exchanged with.
alter table mcp_connect_flows add column metadata jsonb not null default '{}';
alter table mcp_connect_flows drop column consent_sha256;

-- Retries of a server that couldn't be checked, and a real challenge,
-- which no later check undoes (D261).
alter table mcp_server_sign_in add column failures integer not null default 0;
alter table mcp_server_sign_in add column challenged boolean not null default false;

-- A sign-in at Dex that came from a connect link.
alter table auth_requests drop constraint auth_requests_kind_check;
alter table auth_requests drop constraint auth_requests_check;
alter table auth_requests add column link_sha256 bytea;
alter table auth_requests add column consent_id text;
alter table auth_requests add constraint auth_requests_kind_check
    check (kind in ('code', 'device', 'connect'));
alter table auth_requests add constraint auth_requests_check check (case kind
    when 'code' then redirect_uri is not null and code_challenge is not null
        and device_sha256 is null and link_sha256 is null
    when 'device' then device_sha256 is not null and redirect_uri is null
        and client_state is null and code_challenge is null and link_sha256 is null
    when 'connect' then link_sha256 is not null and device_sha256 is null
        and redirect_uri is null and code_challenge is null
end);
