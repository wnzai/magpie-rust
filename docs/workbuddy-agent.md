# WorkBuddy agent adapter

Magpie-Rust includes a built-in Rust adapter for the WorkBuddy and WorkBuddy AI desktop model pickers. It writes only the model catalog file and never starts either desktop application.

```sh
magpie-rust agent workbuddy connect --listen 127.0.0.1:8787
magpie-rust agent workbuddy status
magpie-rust agent workbuddy disconnect
```

WorkBuddy reads `~/.workbuddy/models.json`. WorkBuddy AI reads `~/.workbuddy-ai/models.json`. `WORKBUDDY_CONFIG_DIR` takes precedence for WorkBuddy when it names an absolute directory under the selected isolated `--home`. A path outside that home is rejected to prevent writes to an unrelated client profile. A bare JSON array and the object form with `models` and `availableModels` are supported. Existing entries are retained, and a model ID collision stops the operation before any write.

The adapter records the original file and restores it on disconnect. It emits loopback OpenAI chat-completions URLs, context-window choices, output limits, reasoning levels, image support, and tool-call support from the local model catalog.

The native picker selects the active model itself, so omit `--model` for both preview and connect. Disconnect tolerates native reserialization and removes only gateway entries that were added during connect, preserving user-added models.

Use `agent workbuddy-ai` for the international client. Restart the client if the picker has not refreshed. A gateway requiring local caller keys cannot use this adapter. If the endpoint or vendor of a managed entry changes, disconnect stops for manual review.
