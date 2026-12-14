---
sidebar_position: 3
title: Template Redirects
---

# Template redirects

Pro, Business, and Unlimited organizations can render a destination from each
visitor request. Choose **Template** when creating or editing a link, then enter
an inline MiniJinja URL template:

```text
https://example.com/search?q={{ request.query.q | default('') | urlencode }}
```

Template links always use a `307` temporary redirect and return `Cache-Control:
private, no-store`. This prevents a browser or intermediary from caching one
visitor's rendered destination for another visitor.

## Dynamic host policy

By default, an instance does **not** allow templates to choose their destination
host dynamically. Every template destination must start with a fixed literal
absolute HTTP or HTTPS origin, and the host must be complete before the first
template expression. Expressions may appear after the authority is terminated by
`/`, `?`, or `#`:

```text
https://example.com/{{ request.query.q | urlencode }}
https://example.com/search?q={{ request.query.q | urlencode }}
https://example.com?campaign={{ request.query.c | urlencode }}
```

For example, these are rejected while dynamic hosts are disabled:

```text
{{ request.query.target }}
https://{{ request.query.host }}/landing
https://example.com{{ request.query.suffix }}
```

This is intentionally conservative: leading comments or control flow before the
fixed origin are also rejected, even if every branch might eventually produce
the same host. Device-specific destinations are validated independently and may
use different fixed origins from the default destination. Rushomon enforces the
same origin again at render time against the final redirect URL, so existing
non-conforming templates fail closed if dynamic hosts are later disabled.

An administrator can enable **Allow dynamic template hosts** in Instance
Settings when dynamic host routing is explicitly acceptable for the instance.
This increases cloaking and scanner-evasion risk because visitor-, location-,
time-, or randomness-dependent host changes can make proactive moderation less
effective.

## Request context

The following values are available:

| Value | Description |
| --- | --- |
| `request.url` | Full incoming URL |
| `request.method` | HTTP method, such as `GET` or `HEAD` |
| `request.scheme` | Incoming URL scheme |
| `request.host` | Lowercase request hostname |
| `request.path` | Incoming URL path |
| `request.query_string` | Raw query string |
| `request.query` | Last value for each decoded query key |
| `request.query_all` | All decoded values for each query key |
| `request.user_agent` | Visitor User-Agent, if provided |
| `request.referrer` | Visitor referrer, if provided |
| `request.accept_language` | Visitor language preferences, if provided |
| `request.country` | Cloudflare country code, if available |
| `request.city` | Cloudflare city, if available |
| `request.device` | `ios`, `android`, `desktop`, or `other` |
| `link.short_code` | Current link's short code |
| `link.hostname` | Hostname used for this request |
| `link.is_custom_domain` | Whether the request used a custom domain |

`request.headers` contains only these lowercase, non-credential headers:
`accept`, `accept-language`, `dnt`, `referer`, `sec-ch-ua`,
`sec-ch-ua-mobile`, `sec-ch-ua-platform`, `sec-fetch-dest`,
`sec-fetch-mode`, and `user-agent`. Use bracket access for names containing a
hyphen, for example `request.headers['accept-language']`.

Cookies, authorization values, IP and forwarding headers, Cloudflare Access
credentials, environment bindings, and other sensitive headers are
intentionally unavailable. Missing values render as empty strings. Use the
`default` filter when an explicit fallback makes the template clearer.

Always apply `urlencode` to request values used in a URL path or query value.
Rushomon validates the rendered result as an absolute HTTP or HTTPS URL,
applies configured UTM parameters and forwarded visitor query parameters, and
then applies blacklist rules to the final redirect URL.

## Supported subset

Template redirects support inline variable expressions (`{{ }}`), scalar
literals, comparisons, boolean operators, `if`, `for`, and `set` blocks, and
whitespace control. When breaking a template across lines only for readability,
use whitespace control such as `{%-` and `-%}`; otherwise formatting whitespace
can become part of the rendered URL. List, tuple, and map literals are
deliberately unsupported.
The `+`, `*`, and `~` operators are also unsupported because they can
concatenate or repeat variable-length values. The available
filters are deliberately limited to `default`, `urlencode`, `lower`, `upper`,
`trim`, `int`, `float`, `string`, `bool`, `round`, `length`, `join`, `first`,
`random`, `dateformat`, `timeformat`, and `datetimeformat`. The available tests
are `defined`, `undefined`, and `none`. The only global functions are `now()`
and `randrange()`. `random` selects an item from a request-provided sequence
such as repeated query parameters, and `randrange` generates an integer in a
range:

```text
https://example.com/?channel={{ request.query_all.channel | random }}
```

```text
https://example.com/{% if randrange(100) < 20 %}experiment{% else %}control{% endif %}
```

These utilities are suitable for traffic distribution, not security-sensitive
decisions. Each request is selected independently, so retries can use a
different destination.

The `now()` function returns the current UTC Unix timestamp in seconds. Use
`dateformat`, `timeformat`, or `datetimeformat` to create time-based rules or URL
values:

```text
https://example.com/archive/{{ now() | dateformat(format="short") }}
```

The format filters accept `short`, `medium`, `long`, `full`, and custom format
strings using Jiff's `strftime`-style syntax such as `%Y-%m-%d` or `%H:%M`.
`datetimeformat` and `timeformat` also accept `iso` and `unix`. Named timezone
conversion is not enabled; do not pass a `tz` argument. `now()` is always UTC.

Template source is limited to 4 KiB (4096 UTF-8 bytes), rendered output to 8
KiB, and execution to 10,000 MiniJinja fuel units to protect redirect
availability. Fuel is a conservative resource budget, not hard allocator
isolation or a formal security boundary; the restricted language subset and
output limits remain necessary defense-in-depth.

Templates use the MiniJinja runtime. Includes, imports, template inheritance,
asynchronous filters, custom global functions, methods, object calls, and all
other filters, tests, and functions are not available. In particular, `range`,
`format`, `replace`, `sort`, `map`, `select`, `batch`, `split`, `list`,
`lipsum`, composite literals, and variable-length concatenation or repetition
are unsupported. Syntax errors and unsupported features are rejected
when the link is saved. A runtime error, invalid rendered URL, or unavailable
moderation check sends the visitor to the standard not-found page and does not
record a click.

Device-specific destinations use the same mode as the default destination. If
a link is a template link, every configured device destination must also be a
valid template.

## Runtime enforcement, latency, and availability

After rendering, Rushomon applies configured UTM parameters and forwarded
visitor query parameters, parses the final URL, and performs one combined
template-policy D1 lookup for the link's current billing-account tier, the
instance dynamic-host setting, and exact/domain blacklist state for that final
URL. Exact blacklist rules therefore apply after UTM and query-parameter
mutation, while domain rules continue to apply independently of the query
string. Requests through custom domains may still perform the pre-existing
custom-domain status lookup as well.

Template links require a current Pro, Business, or Unlimited billing tier on
every request. If an account downgrades below Pro, existing template links fail
closed on subsequent requests. Their KV mappings are not rewritten or deleted,
so upgrading the account again automatically restores the same template
redirects without manual resynchronization. Static non-template links are not
subject to this additional runtime tier check.

The combined query avoids extra D1 roundtrips, but template redirects still
depend on D1 in addition to KV. Compared with static redirects, operators should
expect additional lookup latency and increased D1 usage/cost at high traffic
volume. If D1 is unavailable, the policy query fails, the link row cannot be
loaded, the final URL is blacklisted, the tier is insufficient, or the rendered
host violates the instance policy, the visitor is sent to the standard
not-found page and no click analytics are recorded. This fail-closed behavior
is deliberate.

## CSV and deployment

Exports include an `is_template` column so a template cannot be mistaken for a
static destination. CSV import deliberately rejects template rows; create them
through the link form or API so their required `307` behavior is explicit.

Apply the database migration before deploying the template-aware Worker. The
migration is safe for the older Worker because existing rows default to static
mode, while the new Worker's link queries expect the `is_template` column to
exist. There is no separate template-write feature flag: template writes become
available with the template-aware deployment. An older Worker ignores the KV
mode flag and can interpret template source as a static destination. If the
Worker must be rolled back, disable template links and resynchronize their KV
mappings first.
