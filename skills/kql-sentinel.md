# Skill: KQL for Microsoft Sentinel / Defender (hunting and DFIR)

Use when writing, reviewing or explaining Kusto Query Language for Sentinel (Log Analytics) or Defender Advanced Hunting. You cannot run queries; give the operator queries to run and label every assumption. Never invent table or column names: if unsure, say so and give a `getschema` / `take 5` query to confirm.

## Workflow
1. Clarify: question, time window (UTC), tables available, workspace vs Advanced Hunting.
2. Start narrow: time filter first, then table-level filters, then `project`, then joins/aggregation.
3. Validate with `take 10` / `count` before trusting results; check for empty tables and ingestion lag (`ingestion_time()`).
4. Report what a query can and cannot see (coverage gaps, retention, missing connectors).

## Performance rules
- Always filter time first: `| where TimeGenerated > ago(7d)` (Advanced Hunting: `Timestamp`).
- Prefer `has` / `has_any` / `==` over `contains` (term index is much faster); `has_cs`/`==` for case-sensitive. Avoid leading-wildcard `*`, and avoid `search *` and `union *`.
- Filter before `join`; put the smaller table on the left; use `join kind=inner/leftanti/leftsemi` deliberately; use `hint.strategy=shuffle` for large keys.
- `project` / `project-away` early to cut columns; `summarize` before `join` when possible.
- Use `let` for reusable lists/functions; `materialize()` for repeated expensive subqueries.
- Use `parse_json()` / `todynamic()` once, then reuse; use `extract`, `parse`, `parse_kv` rather than repeated regex.
- Time-bucket with `bin(TimeGenerated, 1h)`.

## Operators cheat sheet
`where`, `project`, `extend`, `summarize count(), dcount(), make_set(), make_list(), arg_max(), min(), max() by`, `join`, `union`, `lookup`, `mv-expand`, `mv-apply`, `top`, `sort by`, `distinct`, `render timechart`, `datatable`, `externaldata` (only with operator approval), `ago()`, `datetime_diff()`, `iff()`, `case()`, `coalesce()`, `isnotempty()`, `tostring()`, `parse_ipv4()`, `ipv4_is_private()`, `geo_info_from_ip_address()`, `format_datetime()`.

## Common Sentinel tables
- Sign-ins/identity: `SigninLogs`, `AADNonInteractiveUserSignInLogs`, `AuditLogs`, `AADServicePrincipalSignInLogs`, `IdentityInfo`, `BehaviorAnalytics`.
- Windows: `SecurityEvent` (EventID 4624/4625/4648/4672/4688/4697/4698/4720/4728/4732/4768/4769/4776/1102), `Event`, `WindowsEvent`.
- Defender endpoint (Sentinel): `DeviceProcessEvents`, `DeviceNetworkEvents`, `DeviceFileEvents`, `DeviceRegistryEvents`, `DeviceLogonEvents`, `DeviceImageLoadEvents`, `DeviceEvents`, `DeviceInfo`.
- Cloud/M365: `OfficeActivity`, `CloudAppEvents`, `AzureActivity`, `EmailEvents`, `EmailUrlInfo`, `UrlClickEvents`.
- Network/other: `CommonSecurityLog`, `Syslog`, `DnsEvents`, `AzureDiagnostics`, `ThreatIntelligenceIndicator`/`ThreatIntelIndicators`, `SecurityAlert`, `SecurityIncident`, `Heartbeat`, `Watchlist` (`_GetWatchlist("name")`).
Column names differ between workspace schema and Advanced Hunting (`TimeGenerated` vs `Timestamp`); say which you target.

## Patterns
Failed then successful sign-in (password spray / brute force):
```kql
let window = 1h;
SigninLogs
| where TimeGenerated > ago(1d)
| summarize Failures = countif(ResultType != "0"), Successes = countif(ResultType == "0"),
            Users = dcount(UserPrincipalName) by IPAddress, bin(TimeGenerated, window)
| where Failures > 20 and Users > 5
```
Rare process by parent/command line (stacking):
```kql
DeviceProcessEvents
| where TimeGenerated > ago(14d)
| summarize Hosts = dcount(DeviceName), Runs = count() by FileName, ProcessCommandLine
| where Hosts <= 2
| order by Runs asc
```
Encoded PowerShell / LOLBins:
```kql
DeviceProcessEvents
| where TimeGenerated > ago(7d)
| where FileName in~ ("powershell.exe","pwsh.exe") and ProcessCommandLine has_any ("-enc","-encodedcommand","FromBase64String","IEX","DownloadString")
| project TimeGenerated, DeviceName, AccountName, InitiatingProcessFileName, ProcessCommandLine
```
Timeline pivot around a host or user (read-only investigation):
```kql
let t0 = datetime(2026-01-01T00:00:00Z); let host = "HOSTNAME";
union isfuzzy=true DeviceProcessEvents, DeviceNetworkEvents, DeviceFileEvents, DeviceLogonEvents
| where TimeGenerated between (t0 .. t0 + 2h) and DeviceName =~ host
| project TimeGenerated, Type, ActionType, AccountName, FileName, ProcessCommandLine, RemoteIP, RemoteUrl
| order by TimeGenerated asc
```
Impossible travel / new country per user, mailbox rule creation (`OfficeActivity | where Operation in ("New-InboxRule","Set-InboxRule")`), audit log tampering (`SecurityEvent | where EventID == 1102`), new service/scheduled task (4697/4698) follow the same shape: time filter, narrow filter, `summarize` by entity, threshold.

## Analytics rule guidance
- Include entity columns (Account, Host, IP) and `project` only needed fields; keep rule queries under limits and lookback aligned with run frequency.
- Account for ingestion delay (query a lookback slightly longer than the schedule and de-duplicate).
- Map to MITRE ATT&CK tactics/techniques; document false-positive sources and tuning (watchlists for allowlists).

## Output format
Give: purpose, the query in a fenced `kql` block, what each stage does, expected columns, false positives, and how to pivot next. Flag anything that relies on an assumed column or connector.
