# Use the Anthropic-compatible API

Configure the client's server address as `http://localhost:8080` and select an
enabled chat model. The message endpoint is `POST /v1/messages`.

## Send a message

```bash
curl --fail-with-body http://localhost:8080/v1/messages \
  -H 'Content-Type: application/json' \
  -H 'anthropic-version: 2023-06-01' \
  -d '{"model":"your-enabled-chat-model-id","max_tokens":64,"messages":[{"role":"user","content":"Say hello."}]}'
```

Replace the example model ID with an enabled model from `/v1/models`.
Use the configured inference credential through `x-api-key` or Bearer
authentication. If both are present, Bearer takes precedence.

## Check supported behavior

The interface translates the supported Messages, tool-use, and streaming subset
through the selected worker. Tools execute in the client. Provider-hosted tools
are not implemented.

Fields that the translation cannot use are ignored, not rejected. Examples are
`metadata`, `service_tier`, `cache_control`, `thinking.budget_tokens`,
provider-hosted tools, and `redacted_thinking` blocks. Each ignored part is named
in the `X-Lemonade-Warning` response header, separated by ` | `. A non-streaming
reply also lists them in `warnings`; a stream lists them in `message_delta`.
`thinking: {"type":"disabled"}` turns reasoning off on models whose chat template
supports it. Earlier `thinking` blocks go back to the model, whose chat template
decides whether it reads them.

A stream that stays silent for 10 seconds, for example while a model loads or reads
a long prompt, sends `ping` events. An error after the first `ping` arrives as an
`error` event, because the HTTP status is already sent. `message_delta` reports the
input and output token counts.

`output_config.effort` sets how much a model with thinking levels thinks. Levels the
model lacks become the [nearest one it has](openai.md#choose-how-much-a-model-thinks).
On other models the effort is ignored with a warning. Token counting ignores it.

`POST /v1/messages/count_tokens` counts the system prompt, messages and tools with
the model's own tokenizer and chat template. It works for every chat model on
llama.cpp and ik_llama.cpp, and loads the model when it is not running. Other
engines answer with status 501.

Use **Memory** cache mode for this protocol when a qualified persistent
Chat Completions deployment rejects its request path. Model behavior and tool
quality require a test in the actual client.
