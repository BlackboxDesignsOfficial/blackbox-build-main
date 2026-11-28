# Security Policy

## Supported versions

| Version | Supported |
|---------|-----------|
| 0.3.x   | Yes       |

## Reporting a vulnerability

If you find a security issue in Blackbox Build (for example token leakage, unsafe agent process spawning, or exposure of local secrets), report it privately to the maintainer of the copy you use, through the private security-advisory feature of the repository you got it from. Do not open a public issue for a sensitive vulnerability until a fix is available.

Please include:

- a clear description of the issue,
- steps to reproduce,
- the impact, if known.

## Local security notes

- **API keys** (official, relay, Pexels, speech-to-text, Coding Embed) go to the **OS secret store** when *Store API keys in the system keychain* is on (macOS Keychain, Windows Credential Manager, Linux Secret Service). Otherwise they stay in `secrets.json` (and, for the Coding Embed key, `coding-embed.key`) in the app data folder, mode `0600` on Unix. Switching the setting moves the keys.
- Non-secret metadata (relay base URL, default model, the Coding Embed URL and model in `coding-embed.json`) is stored as plain files.
- Custom provider keys may also be written to the independent agent home (`agent-home/config.toml`); do not commit it.
- Prefer the official Grok sign-in or the CLI's own authentication over pasting long-lived keys into chats.
- Always-approve mode and automations can run agent actions without per-step prompts. Enable them only for sessions you trust.
- The Coding Agent's `neuro_job`, `neuro_task` and `neuro_package` tools run shell commands. They go through the Grok Build CLI's permission rules like any MCP tool: in Ask mode each call is shown for approval, and "Always allow" for one of these tools allows every command it runs. Deny them with a `[permission]` rule such as `MCPTool(blackbox-neuro__neuro_job)` if you do not want them. Jobs refuse to send answers to password, token or key prompts, and they end with their session.
- Support bundles, Doctor exports and session diagnostic packages never include `secrets.json`, keychain material or raw API keys.
- Remote IM binding QR codes are generated locally; binding URLs are not sent to QR image services.
- Plugin CLI arguments that contain secrets are delivered through a private stdin pipe, not the process command line, and authentication output is redacted.
