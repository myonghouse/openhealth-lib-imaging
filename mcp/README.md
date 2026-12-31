# OpenHealth Imaging MCP

This stdio server bridges a **single operator-selected file** to a configured inference service. It does not start a model, install a client integration, scan a directory or listen on a TCP port. The offline viewer never contacts the service. Model output needs independent review.

## Prepare

From the repository root with Node.js 22.13+ and npm:

```sh
npm ci --prefix sdk
npm run build --prefix sdk
npm ci --prefix mcp --ignore-scripts
npm test --prefix mcp
node mcp/server.mjs
```

With no settings only `imaging_status` is visible. Use your MCP client's stdio configuration to spawn the server. The example paths are placeholders, and the model must already be served by a compatible local runtime.

```json
{
  "mcpServers": {
    "imaging-local": {
      "command": "node",
      "args": ["/absolute/path/to/openhealth-lib-imaging/mcp/server.mjs"],
      "env": {
        "OH_AI_SCOPE": "local",
        "OH_AI_MODE": "vision",
        "OH_AI_ENDPOINT": "http://127.0.0.1:11434/v1/chat/completions",
        "OH_AI_MODEL": "your-local-vision-model",
        "OH_AI_INPUT": "/absolute/path/to/slice.png"
      }
    }
  }
}
```

Use separate server entries for local and external providers, or for distinct inputs. Restart after changing the selected file. The server snapshots the file at startup and does not accept a path, endpoint, key or model from a tool call. Configure a trusted local runtime that will not proxy or log the input elsewhere.

| Tool | Input and result |
| --- | --- |
| `imaging_status` | No arguments. Returns mode, scope, readiness, busy and written flags. No provider call. |
| `imaging_describe` | `{"prompt":"Describe visible image quality limitations."}`. Sends the configured PNG, JPEG or WebP (up to 8 MiB) and prompt to an OpenAI-compatible multimodal chat completions endpoint. Returns untrusted model text to the MCP client. |
| `imaging_segment` | No arguments in local mode. Sends a validated OHAI request, checks the binary result against the request, then writes it once. Returns aggregate counts only. |

Only the configured inference tool is exposed. Concurrent requests return busy. A timeout or failure never triggers a retry or a switch to another provider. `OH_AI_TIMEOUT_MS` defaults to 60000 and is limited to 300000. The MCP client's own timeout should allow for processing and validation.

## Segmentation

Set `OH_AI_MODE=ohai`, `OH_AI_INPUT` to an absolute path to an exported request, `OH_AI_OUTPUT` to a new absolute filename in an existing private directory, and `OH_AI_ENDPOINT` to your OHAI processor. The service accepts POST application/octet-stream and responds with an [OHAI result](../sdk/OHAI.md). No model name is required for this route. A general chat model cannot substitute for this service. Output publication uses an exclusive hard link and requires a filesystem supporting hard links. A successful result is never applied automatically.

## External inference

External inference sends sensitive bytes outside the machine. Only enable this for an approved endpoint and input. Set `OH_AI_SCOPE=external`, a full HTTPS endpoint without embedded credentials, query or fragment, and `OH_AI_ALLOW_EXTERNAL=yes` in the host environment. Supply `OH_AI_API_KEY` via your client secret manager or process environment if required. Never put keys in the browser, tool arguments, configuration committed to Git or an MCP prompt.

External calls additionally require `"confirmExternal":true` in the tool arguments. This field is a request flag, not proof of human approval. Configure the host to ask before each inference tool call. The provider receives the complete selected file, including burned-in text or embedded metadata. The host also sees the returned text or counts. Even local inference can disclose information through a cloud-hosted MCP client. Use appropriate consent and handling controls. No configuration or real patient file is included.

## SDK without MCP

Import `visionAdapter` or `segmentationAdapter` from `@openhealth/imaging/ai` in trusted host code. Supply a fetch-compatible transport as the optional second argument for a custom runtime or test. Vision returns model and text. Segmentation returns packet and decoded result. No server-side secret belongs in browser code.

```ts
import { visionAdapter } from "@openhealth/imaging/ai";
const describe = visionAdapter({
  scope: "local",
  endpoint: "http://127.0.0.1:11434/v1/chat/completions",
  model: "your-local-vision-model",
});
const { text } = await describe(pngBytes, "Describe image quality.", { signal });
```
