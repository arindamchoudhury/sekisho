# Spike: the gateway's MCP behaviour on agentgateway v1.8.1

Run 2026-12-07 for plan 5, Task 2 (`v1.8.1`, `b22a72a0`). Compose: the test
kit's mock (MCP servers, authorization server, upstream), a second copy of it
as stand-in extAuthz and ext_proc hooks, two agentgateways sharing
`SESSION_KEY`, and a Python client in a container. All 23 rows were run.

## Verdict

21 rows hold (some with limits, below). **Row 5 fails**, and so does row 18's
"ext_proc can replace it": ext_proc never sees the response phase of a failed
upstream call or token exchange.

Cause (`crates/agentgateway/src/proxy/httpproxy.rs`, `ResponsePolicies::apply`):
"ext_proc is only intended to run on responses from upstream". For MCP, an
upstream 401 or 403 becomes a gateway `ProxyError` ("mcp: upstream error: 401"),
and so does a failed exchange. Route response `transformations` and
`responseHeaderModifier` do run on these.

## Rows

| Row | Result | Evidence |
|---|---|---|
| 1 | pass | alice and bob each got their own token; 3 calls = 3 exchanges = 3 upstream requests; a swapped token applied on the next call |
| 2 | pass | Every server saw POST, GET, DELETE with no cookie and no client `authorization`; only the exchanged token or the static key; the only `x-sekisho-*` header upstream was the `sekisho` target's `x-sekisho-subject` |
| 3 | pass | Only `sekisho`, or no `extauthz.mcp`: only its tools, 0 requests elsewhere. Calling an excluded target: old protocol 500 -32603 "failed to send message", new 400 -32602 "unknown service github" |
| 4 | pass | A down server and a 401 target are left out of the fan-out, both protocols |
| 5 | **FAIL** | Upstream 401/403 reaches the client unchanged: status, `WWW-Authenticate` with the upstream's `resource_metadata`, empty body. ext_proc got request headers and body only. No `x-sekisho-mcp-server` (the target-level response transformation never appears, even on successful answers) |
| 6 | pass | ext_proc got the whole buffered body (300 KB in one message); session ID prefix rewritten both ways on POST, GET, DELETE |
| 7 | pass | Keep-alive comments pass through ext_proc; revoked at about 2.5 s, stream ended at 3.0 s |
| 8 | pass | A changed condition set: 404 "session not found", a new `initialize` works; adding another route keeps sessions; the old session works again if the set returns |
| 9 | pass | Removed target: old protocol 404 session, new 400 unknown service; `resources/list` omits it; nothing reached it |
| 10 | pass | The second gateway served the first's session (count continued, GET 200, DELETE 202) |
| 11 | pass | GET, POST, DELETE, OPTIONS with no or a bad credential: a known and an unknown environment answer the same |
| 12 | pass, limit | Old-only beside dual: a new client's `server/discover` gets -32601, falls back, everything works, exchange too. Limit: a server speaking only 2026-07-28 can't be reached from a 2025-11-25 session (404 on call, omitted from lists), including after a fallback another server forced. Sekisho's own target must speak both |
| 13 | pass | A 2026 client with the tasks extension gets `sekisho+task-1`; upstream gets `task-1`. Without the capability, and on 2025-11-25, a plain answer |
| 14 | pass | Allow rules hide and refuse (400 -32602); refused calls never reach upstream |
| 15 | pass, note | Metadata is built from the path (bad name 404); on the card route extAuthz runs before `directResponse`. `directResponse.headers` `content-type` is not sent; `responseHeaderModifier.set` fixes it |
| 16 | pass | The query is dropped; mode segments stay whole |
| 17 | pass | The exchange form has `resource` once, audience, subject token, JWT type and Basic client auth; `invalid_target`: 0 upstream requests |
| 18 | **differs** | Exchange 400 `invalid_grant`: client 400 text/plain "invalid request"; exchange 401: **500** (the plan expected 502) "backend authentication failed"; 503: 502; `invalid_target`: 400. No `x-sekisho-mcp-server`; ext_proc sees no response phase |
| 19 | pass | Nothing of a failed target reaches the client or ext_proc in a fan-out |
| 20 | pass, notes | 2025-11-25 elicitation arrives as an SSE request (id `agw_open_n_0`), 2026 as `input_required`; ext_proc sees both and the -32042 error, and can replace a URL ask with a tool error. On 2025-11-25 the gateway initializes upstream with `capabilities: {}` whatever the client declared. Dropping the `url` capability works on 2026, but a server can ignore capabilities. Replacing a buffered request body fails with 500 "content-length mismatch" unless the processor removes `content-length` in the request-headers phase |
| 21 | pass | 2,090,111-byte body passes; 2,100,111 gets 413 (extAuthz `maxRequestBytes`); 5 MB gets a broken pipe; route `buffer` doesn't change it |
| 22 | pass | Hooks stopped: MCP and card 403, fail-open model route 200. ext_proc alone down: 500 on MCP and card, model route 200 |
| 23 | pass | One and two servers, both protocols: the stand-in text (non-ASCII too) or `''`, never an upstream's. rmcp accepts `""`. 4,096 ASCII, 4,096 three-byte, 32 KiB and 64 KiB pass. A failing transform: JSON-RPC -32603 "guardrail check failed" (old protocol still issues a session ID). No `ext_mcp` fallback needed |

Token exchange latency: median echo 3.04 and 2.90 ms with it, 2.78 and 2.63 ms
without (200 calls each, two runs): about 0.25 ms.

Also seen: upstream got `host: mock`, without the port, for a target at `mock:8000`.

## What replaces ext_proc for refusals (proved)

The route's `transformations.response` (in the config below). It turns a
POST with a JSON-RPC id answered 401, 403, or 400/500/502 as text/plain into
200: a tool error for `tools/call`, a JSON-RPC error otherwise, without
`www-authenticate`. Proved on both protocols for `tools/call`, a 1.5 MB call,
`prompts/get` and `resources/read`; notifications, successes, the GET stream,
progress and extAuthz's own 401 are unaffected.

What it can't do: Sekisho never hears of the refusal. It can't mark the
connection `needs_sign_in` from a 401, save the scopes of `insufficient_scope`,
or turn sign-in on from a real challenge (D262, D295). The message is fixed in
the config: no link. `mcp.tool.target` is empty in response CEL; a server name
can only come from `json(request.body).params.name.split('_')[0]`.

Not tested: a loopback front route, so that ext_proc sees the inner route's
answer as upstream's. It would keep what Sekisho learns, at one more hop.

## Final config

Validated; a broken copy was refused. Hosts and secrets are the spike's.

```json
{
 "config": {
  "dns": {
   "maxTtl": "5s"
  }
 },
 "gateways": {
  "sekisho": {
   "port": 3000
  }
 },
 "routes": [
  {
   "name": "mcp-a",
   "gateways": "sekisho",
   "matches": [
    {
     "path": {
      "exact": "/env/a/mcp"
     }
    }
   ],
   "policies": {
    "extAuthz": {
     "host": "hooks:9082",
     "protocol": {
      "http": {
       "addRequestHeaders": {
        "x-sekisho-env": "request.path.split(\"/\")[2]"
       },
       "metadata": {
        "subject": "response.headers[\"x-sekisho-subject\"]",
        "mcp": "response.headers[\"x-sekisho-mcp\"]",
        "instructions": "response.headers[\"x-sekisho-instructions\"]"
       }
      }
     },
     "includeRequestHeaders": [
      "authorization",
      "mcp-session-id",
      "mcp-protocol-version",
      "origin",
      "mcp-method",
      "mcp-name"
     ],
     "includeRequestBody": {
      "maxRequestBytes": 2097152
     },
     "failureMode": "deny"
    },
    "extProc": {
     "host": "hooks:9083",
     "failureMode": "failClosed",
     "processingOptions": {
      "requestBodyMode": "buffered",
      "responseBodyMode": "fullDuplexStreamed"
     }
    },
    "transformations": {
     "request": {
      "remove": [
       "authorization",
       "x-api-key",
       "api-key",
       "x-goog-api-key",
       "cookie",
       "proxy-authorization",
       "x-sekisho-subject",
       "x-sekisho-mcp",
       "x-sekisho-instructions",
       "x-sekisho-env"
      ]
     },
     "response": {
      "metadata": {
       "status": "response.code",
       "type": "default(response.headers['content-type'], '')"
      },
      "set": {
       ":status": "((metadata.status in [401, 403] || (metadata.status in [400, 500, 502] && metadata.type.startsWith('text/plain'))) && request.method == 'POST' && has(json(request.body).id)) ? 200 : metadata.status",
       "content-type": "((metadata.status in [401, 403] || (metadata.status in [400, 500, 502] && metadata.type.startsWith('text/plain'))) && request.method == 'POST' && has(json(request.body).id)) ? 'application/json' : metadata.type"
      },
      "remove": [
       "www-authenticate"
      ],
      "body": "((metadata.status in [401, 403] || (metadata.status in [400, 500, 502] && metadata.type.startsWith('text/plain'))) && request.method == 'POST' && has(json(request.body).id)) ? (json(request.body).method == 'tools/call' ? toJson({'jsonrpc': '2.0', 'id': json(request.body).id, 'result': default(request.headers['mcp-protocol-version'], '') == '2026-07-28' ? {'resultType': 'complete', 'isError': true, 'content': [{'type': 'text', 'text': 'The MCP server refused this call. Check your connection in Sekisho.'}]} : {'isError': true, 'content': [{'type': 'text', 'text': 'The MCP server refused this call. Check your connection in Sekisho.'}]}}) : toJson({'jsonrpc': '2.0', 'id': json(request.body).id, 'error': {'code': -32603, 'message': 'The MCP server refused this call. Check your connection in Sekisho.'}})) : null"
     }
    },
    "mcpAuthorization": {
     "rules": [
      "has(mcp.tool)",
      "has(mcp.prompt)",
      "has(mcp.resource)",
      "has(mcp.task)"
     ]
    },
    "mcpGuardrails": {
     "processors": [
      {
       "kind": "expression",
       "methods": {
        "initialize": "response",
        "server/discover": "response"
       },
       "transform": "mcp.result.merge({'instructions': has(extauthz.instructions) ? string(base64.decode(extauthz.instructions)) : ''})"
      }
     ]
    }
   },
   "backends": [
    {
     "mcp": {
      "targets": [
       {
        "name": "sekisho",
        "mcp": {
         "host": "http://mock:8000/mcp/sekisho"
        },
        "policies": {
         "transformations": {
          "response": {
           "set": {
            "x-sekisho-mcp-server": "'sekisho'"
           }
          },
          "request": {
           "set": {
            "x-sekisho-subject": "extauthz.subject"
           }
          }
         }
        }
       },
       {
        "name": "github",
        "mcp": {
         "host": "http://mock:8000/mcp/github/auth-oauth"
        },
        "condition": "(\",\" + extauthz.mcp + \",\").contains(\",github,\")",
        "policies": {
         "transformations": {
          "response": {
           "set": {
            "x-sekisho-mcp-server": "'github'"
           }
          }
         },
         "backendAuth": {
          "oauthTokenExchange": {
           "host": "hooks:9082",
           "path": "/oauth/exchange",
           "subjectToken": {
            "source": {
             "expression": "extauthz.subject"
            },
            "tokenType": "urn:ietf:params:oauth:token-type:jwt"
           },
           "audiences": [
            "urn:sekisho:mcp:a:github"
           ],
           "resources": [
            "http://mock:8000/mcp/github/auth-oauth"
           ],
           "clientAuth": {
            "method": "clientSecretBasic",
            "clientId": "sekisho-gateway",
            "clientSecret": "spike-secret"
           },
           "cache": {
            "maxEntries": 0
           }
          }
         }
        }
       },
       {
        "name": "static",
        "mcp": {
         "host": "http://mock:8000/mcp/static"
        },
        "condition": "(\",\" + extauthz.mcp + \",\").contains(\",static,\")",
        "policies": {
         "transformations": {
          "response": {
           "set": {
            "x-sekisho-mcp-server": "'static'"
           }
          }
         },
         "requestHeaderModifier": {
          "set": {
           "x-api-key": "static-key"
          }
         }
        }
       },
       {
        "name": "open",
        "mcp": {
         "host": "http://mock:8000/mcp/open"
        },
        "condition": "(\",\" + extauthz.mcp + \",\").contains(\",open,\")",
        "policies": {
         "transformations": {
          "response": {
           "set": {
            "x-sekisho-mcp-server": "'open'"
           }
          }
         }
        }
       }
      ],
      "prefixMode": "always",
      "failureMode": "failOpen",
      "sseKeepAlive": "1s",
      "statefulMode": "stateful"
     }
    }
   ]
  },
  {
   "name": "mcp-resource-metadata",
   "gateways": "sekisho",
   "matches": [
    {
     "path": {
      "regex": "^/\\.well-known/oauth-protected-resource/env/[a-z0-9-]{1,63}/mcp$"
     }
    }
   ],
   "policies": {
    "directResponse": {
     "status": 200,
     "headers": {
      "content-type": "application/json"
     },
     "bodyExpression": "toJson({\"resource\": \"http://gw:3000/env/\" + request.path.split(\"/\")[4] + \"/mcp\"})"
    },
    "responseHeaderModifier": {
     "set": {
      "content-type": "application/json"
     }
    }
   }
  },
  {
   "name": "a2a-card-a",
   "gateways": "sekisho",
   "matches": [
    {
     "path": {
      "exact": "/env/a/a2a/x/.well-known/agent-card.json"
     }
    }
   ],
   "policies": {
    "extAuthz": {
     "host": "hooks:9082",
     "protocol": {
      "http": {
       "addRequestHeaders": {
        "x-sekisho-env": "request.path.split(\"/\")[2]"
       },
       "metadata": {
        "subject": "response.headers[\"x-sekisho-subject\"]",
        "mcp": "response.headers[\"x-sekisho-mcp\"]",
        "instructions": "response.headers[\"x-sekisho-instructions\"]"
       }
      }
     },
     "includeRequestHeaders": [
      "authorization",
      "mcp-session-id",
      "mcp-protocol-version",
      "origin",
      "mcp-method",
      "mcp-name"
     ],
     "includeRequestBody": {
      "maxRequestBytes": 2097152
     },
     "failureMode": "deny"
    },
    "extProc": {
     "host": "hooks:9083",
     "failureMode": "failClosed",
     "processingOptions": {
      "requestBodyMode": "buffered",
      "responseBodyMode": "fullDuplexStreamed"
     }
    },
    "directResponse": {
     "status": 200,
     "body": "{\"name\":\"card-x\"}",
     "headers": {
      "content-type": "application/json"
     }
    }
   }
  }
 ],
 "llm": {
  "gateways": "sekisho",
  "pathPrefix": "/env",
  "policies": {
   "extAuthz": {
    "host": "hooks:9082",
    "protocol": {
     "http": {
      "addRequestHeaders": {
       "x-sekisho-env": "request.path.split(\"/\")[2]"
      },
      "metadata": {
       "subject": "response.headers[\"x-sekisho-subject\"]",
       "mcp": "response.headers[\"x-sekisho-mcp\"]",
       "instructions": "response.headers[\"x-sekisho-instructions\"]"
      }
     }
    },
    "includeRequestHeaders": [
     "authorization",
     "mcp-session-id",
     "mcp-protocol-version",
     "origin",
     "mcp-method",
     "mcp-name"
    ],
    "includeRequestBody": {
     "maxRequestBytes": 2097152
    },
    "failureMode": "allow"
   },
   "extProc": {
    "host": "hooks:9083",
    "failureMode": "failOpen",
    "processingOptions": {
     "requestBodyMode": "none",
     "responseBodyMode": "fullDuplexStreamed"
    }
   },
   "transformations": {
    "request": {
     "set": {
      ":path": "request.pathAndQuery.regexReplace(\"^/env/[a-z0-9-]+/(anthropic|openai|gemini)/\", \"/env/\")"
     }
    }
   }
  },
  "providers": [
   {
    "name": "p",
    "provider": "openAI",
    "params": {
     "baseUrl": "http://mock:8000/v1",
     "apiKey": "sk-spike"
    }
   }
  ],
  "models": [
   {
    "name": "m1",
    "provider": {
     "reference": "p"
    }
   }
  ]
 }
}
```

## The split route (run after the rows above)

Each MCP route becomes two. The public one keeps `extAuthz`, `extProc` and the
credential removal, sets `x-sekisho-{subject,mcp,instructions}` from
`extauthz.*`, and proxies to `127.0.0.1:3001`. A second gateway there
(`bindAddress: 127.0.0.1`) has the same path match with `mcpAuthorization`,
`mcpGuardrails` and the MCP backend, reading `request.headers[...]` where the
one-route config reads `extauthz.*`. Each target removes those headers
(`requestHeaderModifier.remove`; `sekisho` keeps the subject).

| Checked | Result |
|---|---|
| Row 5 | **pass**: `ext_proc` sees `:status` 401 or 403 with the server's `WWW-Authenticate`, and replaces it with a 200 tool error |
| Row 18 | **pass**: `ext_proc` sees and replaces failed exchanges (400, 401, 503) |
| Rows 1-4, 6-17, 19-23 | same results as on one route, limits included |
| Forged `x-sekisho-*` from a client | ignored, also when the hook gives only a subject, or nothing |
| Port 3001 from another container | connection refused |
| Progress on a slow tool | arrives at 5 s and 10 s, not buffered |
| Fail closed | as row 22 |
| Latency | median call 3.21/3.43 ms against 2.92/3.04 ms on one route (two runs of 200): about 0.3-0.4 ms |

The server's name still comes from the request (`params.name` before the first
`_`): there is no `x-sekisho-mcp-server` header, so Task 12 reads the tool name
for 401 and 403 as it already planned to for failed exchanges. Methods that
name no single tool need their own rule.

Costs and what was not tested:

- Anything sharing the gateway's network namespace can call port 3001 and set
  the headers itself. Sekisho must also refuse upstream URLs that point at
  loopback, or a registered server could reach the inner routes.
- Two routes per environment. Config size and reload time at scale were not
  measured.
- The inner port must be free on the gateway's host.

Split config (validated; a copy with a misspelt `bindAddress` was refused):

```json
{
 "config": {
  "dns": {
   "maxTtl": "5s"
  }
 },
 "gateways": {
  "sekisho": {
   "port": 3000
  },
  "inner": {
   "port": 3001,
   "bindAddress": "127.0.0.1"
  }
 },
 "routes": [
  {
   "name": "mcp-a",
   "gateways": "sekisho",
   "matches": [
    {
     "path": {
      "exact": "/env/a/mcp"
     }
    }
   ],
   "policies": {
    "extAuthz": {
     "host": "hooks:9082",
     "protocol": {
      "http": {
       "addRequestHeaders": {
        "x-sekisho-env": "request.path.split(\"/\")[2]"
       },
       "metadata": {
        "subject": "response.headers[\"x-sekisho-subject\"]",
        "mcp": "response.headers[\"x-sekisho-mcp\"]",
        "instructions": "response.headers[\"x-sekisho-instructions\"]"
       }
      }
     },
     "includeRequestHeaders": [
      "authorization",
      "mcp-session-id",
      "mcp-protocol-version",
      "origin",
      "mcp-method",
      "mcp-name"
     ],
     "includeRequestBody": {
      "maxRequestBytes": 2097152
     },
     "failureMode": "deny"
    },
    "extProc": {
     "host": "hooks:9083",
     "failureMode": "failClosed",
     "processingOptions": {
      "requestBodyMode": "buffered",
      "responseBodyMode": "fullDuplexStreamed"
     }
    },
    "transformations": {
     "request": {
      "remove": [
       "authorization",
       "x-api-key",
       "api-key",
       "x-goog-api-key",
       "cookie",
       "proxy-authorization",
       "x-sekisho-env"
      ],
      "set": {
       "x-sekisho-subject": "extauthz.subject",
       "x-sekisho-mcp": "extauthz.mcp",
       "x-sekisho-instructions": "extauthz.instructions"
      }
     }
    }
   },
   "backends": [
    {
     "host": "127.0.0.1:3001"
    }
   ]
  },
  {
   "name": "mcp-a-inner",
   "gateways": "inner",
   "matches": [
    {
     "path": {
      "exact": "/env/a/mcp"
     }
    }
   ],
   "policies": {
    "mcpAuthorization": {
     "rules": [
      "has(mcp.tool)",
      "has(mcp.prompt)",
      "has(mcp.resource)",
      "has(mcp.task)"
     ]
    },
    "mcpGuardrails": {
     "processors": [
      {
       "kind": "expression",
       "methods": {
        "initialize": "response",
        "server/discover": "response"
       },
       "transform": "mcp.result.merge({'instructions': (\"x-sekisho-instructions\" in request.headers) ? string(base64.decode(request.headers[\"x-sekisho-instructions\"])) : ''})"
      }
     ]
    }
   },
   "backends": [
    {
     "mcp": {
      "targets": [
       {
        "name": "sekisho",
        "mcp": {
         "host": "http://mock:8000/mcp/sekisho"
        },
        "policies": {
         "transformations": {
          "response": {
           "set": {
            "x-sekisho-mcp-server": "'sekisho'"
           }
          },
          "request": {
           "set": {
            "x-sekisho-subject": "request.headers[\"x-sekisho-subject\"]"
           }
          }
         },
         "requestHeaderModifier": {
          "remove": [
           "x-sekisho-mcp",
           "x-sekisho-instructions"
          ]
         }
        }
       },
       {
        "name": "github",
        "mcp": {
         "host": "http://mock:8000/mcp/github/auth-oauth"
        },
        "condition": "(\",\" + request.headers[\"x-sekisho-mcp\"] + \",\").contains(\",github,\")",
        "policies": {
         "transformations": {
          "response": {
           "set": {
            "x-sekisho-mcp-server": "'github'"
           }
          }
         },
         "backendAuth": {
          "oauthTokenExchange": {
           "host": "hooks:9082",
           "path": "/oauth/exchange",
           "subjectToken": {
            "source": {
             "expression": "request.headers[\"x-sekisho-subject\"]"
            },
            "tokenType": "urn:ietf:params:oauth:token-type:jwt"
           },
           "audiences": [
            "urn:sekisho:mcp:a:github"
           ],
           "resources": [
            "http://mock:8000/mcp/github/auth-oauth"
           ],
           "clientAuth": {
            "method": "clientSecretBasic",
            "clientId": "sekisho-gateway",
            "clientSecret": "spike-secret"
           },
           "cache": {
            "maxEntries": 0
           }
          }
         },
         "requestHeaderModifier": {
          "remove": [
           "x-sekisho-subject",
           "x-sekisho-mcp",
           "x-sekisho-instructions"
          ]
         }
        }
       },
       {
        "name": "static",
        "mcp": {
         "host": "http://mock:8000/mcp/static"
        },
        "condition": "(\",\" + request.headers[\"x-sekisho-mcp\"] + \",\").contains(\",static,\")",
        "policies": {
         "transformations": {
          "response": {
           "set": {
            "x-sekisho-mcp-server": "'static'"
           }
          }
         },
         "requestHeaderModifier": {
          "set": {
           "x-api-key": "static-key"
          },
          "remove": [
           "x-sekisho-subject",
           "x-sekisho-mcp",
           "x-sekisho-instructions"
          ]
         }
        }
       },
       {
        "name": "open",
        "mcp": {
         "host": "http://mock:8000/mcp/open"
        },
        "condition": "(\",\" + request.headers[\"x-sekisho-mcp\"] + \",\").contains(\",open,\")",
        "policies": {
         "transformations": {
          "response": {
           "set": {
            "x-sekisho-mcp-server": "'open'"
           }
          }
         },
         "requestHeaderModifier": {
          "remove": [
           "x-sekisho-subject",
           "x-sekisho-mcp",
           "x-sekisho-instructions"
          ]
         }
        }
       }
      ],
      "prefixMode": "always",
      "failureMode": "failOpen",
      "sseKeepAlive": "1s",
      "statefulMode": "stateful"
     }
    }
   ]
  },
  {
   "name": "mcp-resource-metadata",
   "gateways": "sekisho",
   "matches": [
    {
     "path": {
      "regex": "^/\\.well-known/oauth-protected-resource/env/[a-z0-9-]{1,63}/mcp$"
     }
    }
   ],
   "policies": {
    "directResponse": {
     "status": 200,
     "headers": {
      "content-type": "application/json"
     },
     "bodyExpression": "toJson({\"resource\": \"http://gw:3000/env/\" + request.path.split(\"/\")[4] + \"/mcp\"})"
    }
   }
  },
  {
   "name": "a2a-card-a",
   "gateways": "sekisho",
   "matches": [
    {
     "path": {
      "exact": "/env/a/a2a/x/.well-known/agent-card.json"
     }
    }
   ],
   "policies": {
    "extAuthz": {
     "host": "hooks:9082",
     "protocol": {
      "http": {
       "addRequestHeaders": {
        "x-sekisho-env": "request.path.split(\"/\")[2]"
       },
       "metadata": {
        "subject": "response.headers[\"x-sekisho-subject\"]",
        "mcp": "response.headers[\"x-sekisho-mcp\"]",
        "instructions": "response.headers[\"x-sekisho-instructions\"]"
       }
      }
     },
     "includeRequestHeaders": [
      "authorization",
      "mcp-session-id",
      "mcp-protocol-version",
      "origin",
      "mcp-method",
      "mcp-name"
     ],
     "includeRequestBody": {
      "maxRequestBytes": 2097152
     },
     "failureMode": "deny"
    },
    "extProc": {
     "host": "hooks:9083",
     "failureMode": "failClosed",
     "processingOptions": {
      "requestBodyMode": "buffered",
      "responseBodyMode": "fullDuplexStreamed"
     }
    },
    "directResponse": {
     "status": 200,
     "body": "{\"name\":\"card-x\"}",
     "headers": {
      "content-type": "application/json"
     }
    }
   }
  }
 ],
 "llm": {
  "gateways": "sekisho",
  "pathPrefix": "/env",
  "policies": {
   "extAuthz": {
    "host": "hooks:9082",
    "protocol": {
     "http": {
      "addRequestHeaders": {
       "x-sekisho-env": "request.path.split(\"/\")[2]"
      },
      "metadata": {
       "subject": "response.headers[\"x-sekisho-subject\"]",
       "mcp": "response.headers[\"x-sekisho-mcp\"]",
       "instructions": "response.headers[\"x-sekisho-instructions\"]"
      }
     }
    },
    "includeRequestHeaders": [
     "authorization",
     "mcp-session-id",
     "mcp-protocol-version",
     "origin",
     "mcp-method",
     "mcp-name"
    ],
    "includeRequestBody": {
     "maxRequestBytes": 2097152
    },
    "failureMode": "allow"
   },
   "extProc": {
    "host": "hooks:9083",
    "failureMode": "failOpen",
    "processingOptions": {
     "requestBodyMode": "none",
     "responseBodyMode": "fullDuplexStreamed"
    }
   },
   "transformations": {
    "request": {
     "set": {
      ":path": "request.pathAndQuery.regexReplace(\"^/env/[a-z0-9-]+/(anthropic|openai|gemini)/\", \"/env/\")"
     }
    }
   }
  },
  "providers": [
   {
    "name": "p",
    "provider": "openAI",
    "params": {
     "baseUrl": "http://mock:8000/v1",
     "apiKey": "sk-spike"
    }
   }
  ],
  "models": [
   {
    "name": "m1",
    "provider": {
     "reference": "p"
    }
   }
  ]
 }
}
```
