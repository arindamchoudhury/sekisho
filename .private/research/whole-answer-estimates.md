# Estimating an answer that comes whole without usage (2027-01-02)

Research for issue #68 and D410, by an Opus agent at high effort, read-only.
Nothing was run against a live provider.

## Is `usage` required?

- OpenAI Chat Completions and Responses: no, in neither `required` list
  (openai-openapi `8485dc76`, 2026-12-30).
- Gemini: `usageMetadata` isn't marked required (v1beta discovery, revision
  20261229).
- Anthropic Messages: yes (anthropic-sdk-python 2.25.0, 2026-12-22).
- No named host was found that leaves it out of whole answers. OpenRouter says
  it is always there. simonw/llm #1697 reports the case without a name.

## Which text

The fields of a whole answer that a stream gives as deltas:

| API | Counted | Not, as on streams |
|---|---|---|
| Messages | `text`, `thinking`, `input` of a tool call (compact JSON; `{}` streams nothing) | signatures, citations, server tools' results, `redacted_thinking`, compaction |
| Chat | `content`, `reasoning_content`, `reasoning`, `tool_calls[].function.arguments` | `refusal`, `function_call`, custom tools' input, audio transcripts |
| Responses | `output_text`, `refusal`, reasoning's `summary` and `content`, `arguments`, custom tools' `input`, code interpreter's `code`, shell `commands`, an apply-patch call's `diff` (its delta event is in Vercel's AI SDK, not in OpenAI's OpenAPI file) | every `*_output` item, `encrypted_content`, search and computer calls |
| Gemini | `text`, `functionCall.args` | `executableCode`, `inlineData`, `codeExecutionResult` |

A stream's count is the sum of its deltas' counts, so it is usually a little
higher than a whole answer's.

1 MiB of text is about 262,000 to 275,000 `o200k` tokens of this repository's
Markdown, 241,000 of its Rust and 209,000 of the Apache license (measured by a
reviewer with an approximation of the tokenizer).

An output count of 0 can be true: Anthropic documents filling the prompt cache
with `max_tokens: 0`, and Gemini answers a blocked prompt without output.

## agentgateway (fork `3bb4f713`, read, not run)

- An answer translated to Messages gets zeros for counts nobody gave
  (`conversion/completions.rs`), so zeros beside text are no counts.
- It buffers a whole answer (32 MiB at most), decompresses it before the
  response policies and compresses it again after them
  (`encode_deferred_response`, `llm/mod.rs`).

## Other gateways

| Project | Whole answer without usage |
|---|---|
| LiteLLM `4f527c9` | 0 tokens, $0; since PR #59299 (2026-12-17) with a `usage_missing` flag |
| New API `ed47b31` | Estimated. Chat: content and reasoning, no tool calls. Reads the whole body without a limit; issue #5698 reports running out of memory |
| One API `8df4a26` | Estimated from `message.content` alone |
| Kong `f545024` | A word count of `message.content` in the older plugin |
| Cloudflare (docs 2026-12-14) | A cost only where the answer has token counts |
| Obot `ad06e3400` | Stays at 0, unless its gateway counted |
| ACH `59a77f2` | Counts nothing itself: it reads LiteLLM's figures |

## Cost of counting

`tiktoken` 5.9.2 on 4 MiB texts, release build, on this machine: English prose 2.5 ms;
digits 6 ms; Chinese 0.4 s; one letter repeated, spaces or symbols 1.0 to 1.5 s.
With at most 1 MiB kept, the worst case is a quarter of that.
