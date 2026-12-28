# Alerts

Sekisho can tell another program, or a chat channel, that something happened.
An admin adds a **webhook endpoint**, a URL, and Sekisho sends it signed
messages.

**Today only a test message is sent.** You can choose the types of alerts
below for an endpoint, but nothing sends them yet. Set an endpoint up, test
it, and it is ready for them.

## Adding an endpoint

```bash
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/webhooks \
  -d '{"name": "Ops", "url": "https://hooks.example.com/sekisho",
       "format": "standard", "events": ["budget.exhausted"],
       "environment": "data-team"}'
```

| Field | Meaning |
|---|---|
| `name` | What people call it. A test message in a chat shows it |
| `url` | Where messages go. It must begin with `https://`, and have no user name, no password and nothing after a `#`. A query is allowed |
| `format` | `standard`, `chat` or `teams`: see [the formats](#the-formats). `standard` when left out |
| `events` | The types it gets. Empty, or left out, is every type, those that come later too |
| `environment` | The environment whose alerts it gets. `null`, or left out, is the whole install. It can't be changed later |
| `include_person_names` | Whether a message about a person names them. `false` when left out |
| `allow_private_network` | Whether the URL may lead into a private network. `false` when left out: see [private receivers](#private-receivers) |

The types you can choose:

- `budget.threshold_crossed`
- `budget.exhausted`
- `catalog.entry_quarantined`
- `catalog.entry_quarantine_lifted`
- `audit.write_failed`

The answer is 201 with the endpoint and its `secret`, which begins with
`whsec_`. **Keep the secret now: it isn't shown again.** The URL is never shown
again either, since it can be a secret itself. Answers have its host, as
`url_host`.

Sekisho checks the URL when you save it. The host must resolve, to addresses
[that may be used](running.md#private-and-refused-addresses), and mustn't be
Sekisho's own. It checks both again before each message.

## The routes

They are for admins.

| Method and path | What it does |
|---|---|
| `GET`, `POST /api/v1/webhooks` | List the endpoints; add one |
| `GET`, `PATCH`, `DELETE /api/v1/webhooks/{id}` | Read, change or delete one. `PATCH` takes the fields above but `environment`, and `disabled` |
| `POST /api/v1/webhooks/{id}/rotate-secret` | [Give it a new secret](#a-new-secret) |
| `POST /api/v1/webhooks/{id}/test` | Send it a test message (202, with the delivery's `id`) |
| `GET /api/v1/webhooks/{id}/deliveries` | [The delivery log](#the-delivery-log) |
| `POST /api/v1/webhooks/{id}/deliveries/{delivery}/redeliver` | Send a message again (202, with the delivery's `id`) |

A test goes to its endpoint alone, whatever `events` it has. Deleting an
endpoint deletes its delivery log. Deleting an environment deletes its
endpoints.

## The formats

**`standard`** is for a program:

```json
{"type": "webhook.test", "timestamp": "2026-12-28T09:30:00Z",
 "data": {"webhook_endpoint_id": "019b64a0-6c1e-7d32-9f3a-5d1f0c2b7a11"}}
```

`timestamp` is when it happened. What `data` holds depends on the type. With
`include_person_names`, a message about a person has their name in
`data.person`.

**`chat`** is one line of text, `{"text": "…"}`, for the incoming webhooks of
Slack, Mattermost, Google Chat and others that take that. The characters `&`,
`<` and `>` are escaped as Slack asks, and an `@` and the `](` of a Markdown
link get an invisible character, so that a name can't call a whole channel or
pass for a link. A tool that doesn't undo the escaping shows `&lt;` for `<`.

**`teams`** is the same line in an Adaptive Card, for a Microsoft Teams
workflow that starts when a webhook request is received. That workflow must
accept requests from **Anyone**: Sekisho has no Microsoft account to sign in
with.

**None of the chat tools was tried live.** The formats follow what the tools
publish.

## Attempts

A message is delivered when the endpoint answers with a 2xx status within 15
seconds. The body of the answer doesn't matter and isn't read. Anything else
is a failed attempt. A redirect is one too: Sekisho follows none.

There are at most eight attempts. The first comes within about a second, if
nothing else waits for that endpoint. The others wait 5 seconds, 5 minutes, 30
minutes, 2 hours, 5 hours, 8 hours and 8 hours after the one before, each give
or take a tenth: about a day in all. If an answer has a `Retry-After` that is
longer, Sekisho waits that long, but no more than 8 hours. After the eighth
attempt the message has failed. The endpoint stays on, and you can send the
message again.

One endpoint gets one message at a time, so a burst goes out at about one a
second from each Sekisho. Each Sekisho sends to eight endpoints at once: a slow
one doesn't delay the others, but eight that don't answer do.

**A 410 (Gone) turns the endpoint off**, with `disabled_reason` `gone`, unless
its URL was replaced while the message was on its way. The message that got the
410 has failed, and the waiting ones are cancelled.

**Pausing.** `PATCH` with `{"disabled": true}` turns an endpoint off, and
`{"disabled": false}` turns it on again. While it is off, nothing new is
sent to it, and a test or a redelivery is a 409. What was waiting is cancelled
and doesn't come back when it is on again. Send it again from the delivery log
if you need it.

**Changing the URL.** Waiting messages go to the new one.

If Sekisho stops in the middle of an attempt, the message is sent again a
minute later at the earliest. So **a message can arrive twice**, with the same
`webhook-id`.

### The delivery log

`GET /api/v1/webhooks/{id}/deliveries` lists what was sent, newest first: 50,
or up to 200 with `limit`. For older ones, give the last one's `id` as
`before`.

| Field | Meaning |
|---|---|
| `id` | The delivery's ID |
| `webhook_id` | The `webhook-id` that the receiver sees |
| `event_type`, `occurred_at` | What happened, and when |
| `state` | `pending`, `delivered`, `failed`, or `cancelled` because the endpoint was turned off |
| `attempts` | How many were begun. A redelivery begins again at 0. One that was cut off because Sekisho stopped counts, and isn't in `log` |
| `next_attempt_at`, `finished_at` | When it is tried next; when it ended |
| `log` | Every attempt that ended, oldest first, also those before a redelivery: `started_at`, the answer's `status`, an `error` when no answer came or it was a redirect, and `duration_ms` |

It never holds the message, the answer's body or the URL. It is kept for as
many days as [model calls](audit.md#how-long-records-are-kept), 90 by default.
A message with a waiting delivery stays longer, and so does everything under a
[legal hold](audit.md#legal-hold).

## For receivers

Messages are signed as [Standard Webhooks](https://www.standardwebhooks.com/)
says, in every format. Use one of its libraries. Each message has these
headers:

| Header | What it holds |
|---|---|
| `webhook-id` | The message's ID, the same at every attempt |
| `webhook-timestamp` | When this attempt was made, in seconds since 1970 |
| `webhook-signature` | One or more signatures with spaces between them, each `v1,` and a base64 HMAC-SHA256 of `{id}.{timestamp}.{body}` |

The key of the HMAC is what the part of the secret after `whsec_` decodes to in
base64, not its text.

1. **Verify the raw body before you parse it.** A body that was parsed and
   written again can differ, and then no signature fits.
2. **Try each signature.** There are two for a day after the secret was
   replaced. One that fits is enough.
3. **Refuse a `webhook-timestamp` more than 5 minutes off**, so that nobody can
   send you an old message again. The libraries do this.
4. **Remember each `webhook-id` for at least three days**, and do nothing for
   one you have seen: the last attempt can come more than two days after the
   first. An admin can also send an old message again on purpose, with its old
   ID.
5. **Answer with a 2xx first, then do the work.** You have 15 seconds.

## A new secret

`POST /api/v1/webhooks/{id}/rotate-secret` answers with a new `secret`. The
old one signs too for 24 hours, until `previous_secret_until`, so you have that
long to give the receiver the new one. If you rotate again within the 24 hours,
the oldest secret goes at once.

**If a secret leaked,** whoever has it can send your receiver messages that
look like Sekisho's, for as long as the receiver takes that secret. Nothing in
Sekisho ends that. Give the endpoint a new secret, and at once put it in the
receiver **in place of** the leaked one: don't keep both. No message is lost,
since Sekisho signs with both for the 24 hours.

If the `SEKISHO_ENCRYPTION_KEY` changed, Sekisho can't read an endpoint's URL
and secret any more. It sends nothing, and the delivery log says so. Give the
URL again with `PATCH`, and rotate the secret.

## For admins

- **A chat tool's URL is itself the secret.** Whoever has it can post to the
  channel, and the tool checks no signature. If it leaks, replace it in the
  tool.
- **Everyone in the channel reads the alerts.** Think of that before you turn
  `include_person_names` on.
- **"Delivered" from Teams means that its service took the message**, not that
  it was posted. Look at the channel after a test.
- **When an admin leaves,** look at the endpoints they made (`created_by`). They
  go on working, and may lead to a place only that person reads.
- Adding, changing and deleting an endpoint, a new secret, and a 410 that turns
  one off are [audit records](audit.md#providers-environments-catalogs-and-settings).
  Tests, redeliveries and failed deliveries aren't.

### Private receivers

A receiver in your own network needs `"allow_private_network": true`. This lets
Sekisho reach into your network at an address that an admin chose, so turn it
on only where you need it. Cloud metadata addresses are refused with it too.

It doesn't allow `http://`. If the receiver's certificate comes from a private
certificate authority, add that authority to the system's certificate store
where Sekisho runs.

Sekisho uses no HTTP proxy for webhooks. A closed network needs a direct route
to each endpoint.
