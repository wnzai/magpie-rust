<div align="center">

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · **Español** · [Deutsch](README.de.md) · [Français](README.fr.md)

<a href="https://wnzai.github.io/magpie-rust/?lang=es">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mark-dark.svg" />
  <img src="assets/brand/mark.svg" width="88" height="88" alt="Magpie-Rust" />
</picture>
</a>

<h1>Magpie-Rust</h1>

**Un cinturón de seguridad en Rust para tus agentes de programación.**

<a href="https://wnzai.github.io/magpie-rust/?lang=es#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
  <img src="assets/banner-light.svg" width="100%" alt="Magpie-Rust · Un cinturón de seguridad en Rust para tus agentes de programación. 429 → 200 · MCP" />
</picture>
</a>

### **Son las dos de la mañana. Claude Code recibe un `429` y otro agente sigue en bucle.**

Usa tu suscripción primero y una clave API de reserva. Limita las solicitudes por tarea y pausa las nuevas desde el móvil.

**CLI** `7.78 MiB` · **En reposo**&nbsp;`5.4 MiB` · **JSON**&nbsp;`+62 µs p50`

<p><sub>Medición local · macOS arm64 · <a href="docs/benchmarks.json">v0.14.11 ↗</a></sub></p>

[![Stars](https://img.shields.io/github/stars/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust) [![Release](https://img.shields.io/github/v/release/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/wnzai/magpie-rust/ci.yml?style=flat-square&labelColor=24292f&color=16825d)](https://github.com/wnzai/magpie-rust/actions/workflows/ci.yml) [![Downloads](https://img.shields.io/github/downloads/wnzai/magpie-rust/total?style=flat-square&labelColor=24292f&color=485567)](https://github.com/wnzai/magpie-rust/releases) [![License MIT](https://img.shields.io/badge/license-MIT-0B0B0E?style=flat-square&labelColor=24292f)](LICENSE)

**[▶ Simular un 429](https://wnzai.github.io/magpie-rust/?lang=es#live-demo)** · **[🌐 Sitio web](https://wnzai.github.io/magpie-rust/?lang=es)** · **[macOS](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg)** · **[Windows](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi)** · **[Linux](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage)** · **[Android](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk)**

**[Probar MCP con Calc](docs/calc-quickstart.md) · [Primer inicio y avisos](docs/first-run.md)**


```sh
brew trust wnzai/tap &&
  brew install \
    wnzai/tap/magpie-rust
```

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
```

```sh
magpie-rust setup
magpie-rust quota
```

<a href="https://wnzai.github.io/magpie-rust/?lang=es#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.gif" />
  <img src="docs/screenshots/demo-light.gif" width="900" alt="Escenario interactivo de Magpie-Rust (simulado): agentes vinculados a provider/model, failover de grupo en 429, cambio de perfil, barras de cuota, bloqueo de bucles y botón PAUSE del móvil." />
</picture>
</a>


<p>Demo simulada del escenario web (sin conexión local ni llamadas de pago) — <a href="https://wnzai.github.io/magpie-rust/?lang=es#live-demo">pruébala en tu navegador ↗</a></p>

<p>Magpie-Rust es un proyecto independiente en Rust sin afiliación ni respaldo de <a href="https://github.com/yetone/magpie">yetone/magpie</a>.</p>

</div>

### Por qué elegir Magpie-Rust

Usa claves API, modelos locales o cuentas OAuth compatibles con Claude Code, Codex, OpenCode y Gemini CLI.

| Situación | 🦀 **Magpie-Rust** | Probar |
| :--- | :--- | :--- |
| **Editar un proveedor** | Actualiza uno sin enviar los ajustes de los demás. | [`provider update`](docs/provider-edit.md) |
| **Complementos existentes** | Revisa el código y la huella antes de dar tu aprobación. | [`plugin host inspect`](docs/plugin-host.md) |
| **Seis clientes MCP** | Previsualiza los cambios del proyecto antes de conectar. | [`mcp-client preview`](docs/mcp-client.md) |
| **La suscripción llega a su límite** | Pon primero una suscripción compatible y reserva la clave API para los fallos. El proveedor alternativo puede cobrar por el uso. | [429 → 200](https://wnzai.github.io/magpie-rust/?lang=es#live-demo) |
| **El agente se repite** | Bloquea solicitudes duplicadas y limita el número de solicitudes o los bytes de entrada por tarea con `X-Magpie-Task-Id`. | [X-Magpie-Task-Id](docs/architecture.md) |
| **Pausa desde el móvil** | Usa el teléfono vinculado en la misma red local para pausar nuevas solicitudes. Las que están en curso pueden terminar. | [Android](mobile/android/SIGNING.md) |

Un grupo puede probar un proveedor de reserva tras un HTTP 429. Por defecto, un POST que devuelve 503 no se reenvía a otro proveedor.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/showcase-dark.svg" />
  <img src="assets/showcase-light.svg" alt="Agentes → magpie-rust en 127.0.0.1:8787 → pool de proveedores con failover en 429, puente OpenAI ↔ Anthropic y parada móvil." width="960" />
</picture>

## MCP y complementos locales · v0.14.11

Conecta seis clientes MCP sin Bun. Instala Bun por separado para ejecutar herramientas, proveedores de Chat o middleware que hayas revisado.

**[→ Probar Calc con Claude Code u OpenWork](docs/calc-quickstart.md)**

[MCP](docs/mcp.md) · [OpenWork](docs/mcp-client.md) · [Hub](docs/mcp-hub.md) · [Bun](docs/plugin-host.md) · [Desktop](docs/desktop-extensions.md)

<details>
<summary><strong>Ejemplos con OpenWork y Calc</strong></summary>

- **MCP y enlace de clientes nativo en Rust/Tauri (sin Bun/Node):** enrutador stdio vacío por defecto (`mcp serve`), sesiones HTTP loopback opcionales (`mcp hub`), descubrimiento `--on-demand`, `mcp doctor --probe` de solo lectura, bloqueo por cambios `mcp pin`, enlace sin conflictos `mcp-client` para 6 clientes (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`, sin autoaprobación) y pestaña **Extensions** sin conexión en Desktop.
  ```sh
  magpie-rust mcp add local --client openwork -- /abs/path/to/server --stdio
  magpie-rust mcp doctor --probe local --json
  magpie-rust mcp-client preview openwork --project /abs/path/to/workspace
  ```
  [Enrutador MCP](docs/mcp.md) · [Hub](docs/mcp-hub.md) · [Bajo demanda](docs/mcp-on-demand.md) · [Enlace y OpenWork](docs/mcp-client.md) · [Desktop Extensions](docs/desktop-extensions.md)
- **Host local opcional de Bun (`plugin host`, desactivado por defecto):** requiere Bun instalado aparte (se ejecuta con permisos del usuario del SO, no es un sandbox). Aprueba por SHA-256 (`inspect` → `trust` → `enable`) y cambia o revierte versiones sin actualizar Magpie-Rust (`unpack`/`update`/`rollback`). Admite plugins de herramientas OpenCode (`plugin host mcp`), proveedores Chat/Responses/SSE con clave API u OAuth compatible (`plugin host serve`), verificación sin conexión `cases.json` (`check-middleware`) y middleware en primer plano para `POST /v1/chat/completions` (`serve --middleware`).
  ```sh
  magpie-rust plugin host inspect /abs/path/to/plugin --json
  ```

  ```sh
  magpie-rust plugin host trust --name calc /abs/path/to/plugin --sha256 REVIEWED_DIGEST
  magpie-rust plugin host enable --name calc
  ```

  ```sh
  magpie-rust mcp add math --plugin calc --client openwork
  magpie-rust mcp doctor --probe math --json --strict
  ```
  [Plugins y middleware Bun](docs/plugin-host.md) · [Host de proveedores](docs/plugin-provider-host.md) · [Reutilización de workers](docs/plugin-reuse-experiment.md)
- **Puente loopback de Magpie original:** conserva Magpie original solo si necesitas métodos de acceso no compatibles, cuentas/actualizaciones gestionadas, hooks completos `moejs`/`magpie.hooks`, páginas GUI o sincronización de Library. [Puente de plugins](docs/plugin-bridge.md)

</details>

Pasos de actualización, verificación de registro y reversión: [notas de v0.14.23](docs/releases/v0.14.23.md).

Tras actualizar, status, doctor y up avisan si sigue activa una versión anterior. Reiníciala con `magpie-rust down && magpie-rust up`. En Homebrew 7 ejecuta `brew trust wnzai/tap` antes de instalar.

### ¿Qué se puede migrar?

Compara Magpie-Rust v0.14.11 con yetone/magpie v0.1.7847. Magpie-Rust incluye enrutador/Hub MCP en Rust puro, enlace `mcp-client` (con OpenWork), panel Desktop Extensions y un host local opcional de Bun para herramientas, proveedores Chat y middleware Chat revisados; conserva Magpie para métodos de acceso no compatibles, hooks JS completos/`magpie.hooks`, páginas GUI, sincronización de Library y enrutamiento por intención.

Magpie-Rust v0.14.11 · yetone/magpie v0.1.7847 · [Fuentes](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md) · [Pruebas](docs/migration.md)

| Función | Cobertura | Decisión de migración |
| --- | --- | --- |
| Claves API y modelos | Equivalente | Importa proveedores compatibles de Anthropic Messages, OpenAI Chat y Responses, grupos de claves, modelos y `quotaGroups`. Comprueba las entradas omitidas. Edita un proveedor en la aplicación de escritorio o con `provider update`. [↗](docs/provider-edit.md) |
| Configuración de clientes | Parcial | Adaptadores HTTP para Claude Code, Codex, OpenCode y Gemini CLI; enlace MCP sin conflictos `mcp-client` para 6 clientes (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`, sin autoaprobación). Mantén Magpie para otras integraciones como Pi. [↗](docs/mcp-client.md) |
| Grupos de enrutamiento | Parcial | Recrea grupos sin anidar. Cambia `order` por `failover` y `rotate` por `round-robin`. Revisa `usage` y `pace`. No hay `smart`, grupos anidados ni clasificación por intención. |
| OAuth y suscripciones | Parcial | Importa credenciales de Codex, Claude o Gemini. Comprueba el modelo y el protocolo. Conserva Magpie para Copilot. |
| Plugins de proveedor | Parcial | El host local de Bun admite claves API. Para plugins compatibles, inicia sesión con `plugin host login` y luego ejecuta `plugin host serve --oauth` con la sesión guardada. Prueba independiente con autorización simulada en v0.14.13 macOS arm64: `doubao-work`, `kimi-work`, `workbuddy`. [↗](docs/plugin-provider-host.md) · [↗](docs/plugin-bridge.md) |
| Middleware de pasarela | Parcial | Guardia nativa `block-patterns`, verificación sin conexión `cases.json` (`check-middleware`) y Bun opcional en primer plano `serve --middleware` (`request`/`response`/`both`/`event` solo en loopback directo `POST /v1/chat/completions`, texto plano). Conserva Magpie para `moejs`/reescritura de argumentos de herramientas, otros protocolos y `magpie.hooks`. [↗](docs/block-patterns.md) · [↗](docs/plugin-host.md#gateway-middleware) |
| Herramientas y extensiones | Parcial | El host local opcional de Bun `plugin host mcp` ejecuta plugins de herramientas OpenCode revisados por MCP stdio con aprobación SHA-256 y cambio/reversión independiente (`unpack`/`update`/`rollback`). `skills:read` solo se autoriza explícitamente con `plugin host skills --help`; los adaptadores de agente integrados y las páginas sin conexión dependen del paquete y la plataforma. No hay sesión JS compartida ni extensiones de ejecución. Consulta primero `magpie-rust plugin check --help` (main); un resultado detectado no demuestra que el plugin pueda ejecutarse. [↗](docs/plugin-host.md) |
| Plugins de cliente | Ausente | No hay sincronización de plugins de Claude ni paquetes de Pi mediante Library. Gestiona las extensiones en cada cliente. |
| MCP y biblioteca | Parcial | Enrutador stdio nativo en Rust `mcp serve`, `mcp hub` loopback opcional, `--on-demand`, `mcp doctor --probe`, `mcp pin`, `mcp-client` (6 clientes incluido OpenWork) y pestaña Desktop Extensions. Sin OAuth MCP, transporte SSE, compartición MCP remota/LAN ni sincronización de Library/habilidades. [↗](docs/mcp.md) · [↗](docs/mcp-hub.md) · [↗](docs/mcp-on-demand.md) |
| Uso compartido y sincronización | Parcial | Las claves de red local admiten límites diarios de tokens y mensuales en USD (`mcp hub` es solo loopback). Conserva Magpie para la configuración remota y la sincronización WebDAV o S3. |

### Prueba con un cliente

Cierra Claude Code. Previsualiza la importación y revisa los avisos. Haz una copia del registro, importa los proveedores compatibles y crea un grupo con tus modelos. La importación puede copiar credenciales compatibles. Usa `--no-logins` para omitirlas.

```sh
magpie-rust import-magpie --dry-run --no-logins
```

```sh
magpie-rust import-magpie --no-logins
magpie-rust group add safe-g models=p1/m1,p2/m2 routing=failover
magpie-rust claude group/safe-g
magpie-rust up
magpie-rust doctor
```

Al desconectar se restaura la copia de la configuración del cliente. Integra antes los cambios posteriores. El registro importado se conserva.

```sh
magpie-rust disconnect claude
```

Ejecuta `magpie-rust down` solo si iniciaste aquí la pasarela y ningún otro cliente la usa.

> Importa credenciales OAuth de una CLI con sesión iniciada con `magpie-rust auth import codex` (también `claude` o `gemini`). Los tokens se guardan en `~/.config/magpie-rust/magpie.json` (modo 0600 en Unix). Consulta `magpie-rust auth status` y elige un modelo disponible para tu cuenta, por ejemplo `magpie-rust codex codex-oauth/gpt-5.6-luna`.

<details>
<summary><strong>Abrir el simulador o probar en local</strong></summary>

### Prueba una solicitud · Pasarela real con servidores simulados

En la prueba, `POST /v1/messages` con el modelo `group/safe-g` se envía a `p1/m1`. Ante un 429, `p2/m2` responde con 200 y `x-magpie-provider: p2`. Ante un 503, el cliente recibe 503 y el servidor de reserva no recibe nada. Un proveedor de pago puede generar cargos.

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
```

</details>

<details>
<summary><strong>Otros métodos de instalación y ejemplo con tres proveedores</strong></summary>

### Instala en una línea

En Windows x64 descarga el ZIP de la CLI o el MSI de escritorio y verifica la suma de comprobación antes de instalar.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
```

```sh
# añade cuentas (las claves solo en variables de entorno)
magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY
magpie-rust provider add openai --api-key-env OPENAI_API_KEY
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
# un grupo de failover entre planes
magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,openai/gpt-5.5,deepseek/deepseek-v4 routing=failover
# asigna agentes y guarda el escenario
magpie-rust claude group/opus-pool
magpie-rust codex deepseek/deepseek-v4
magpie-rust save work && magpie-rust use work
# arranca, comprueba y lee el registro de uso
magpie-rust up && magpie-rust doctor && magpie-rust quota
```

macOS arm64 / x86_64 · Linux x86_64. El script verifica el `.sha256` e instala `magpie-rust` en `~/.local/bin` (si no está en `PATH`, ejecuta `export PATH="$HOME/.local/bin:$PATH"`). Windows: descarga el `.zip` desde Releases.

</details>

[Notas de versión](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · [Incidencias abiertas](https://github.com/wnzai/magpie-rust/issues) · [PR abiertas](https://github.com/wnzai/magpie-rust/pulls) · [Contribuir](CONTRIBUTING.md) · **[⭐ Star](https://github.com/wnzai/magpie-rust)**

### 🤖 O deja que tu agente lo haga

> Instala magpie-rust desde github.com/wnzai/magpie-rust (con `brew trust wnzai/tap && brew install wnzai/tap/magpie-rust` o el instalador verificado), añade mis proveedores con `magpie-rust provider add`, crea un grupo de failover, asigna mi agente con `magpie-rust claude group/<name>`, ejecuta `magpie-rust up` y `magpie-rust doctor` y muestra `magpie-rust quota` sin hacer ninguna petición de pago.

### Descargas (v0.14.22)

| macOS | Windows | Linux | Interruptor Android |
| :---: | :---: | :---: | :---: |
| [`.dmg` arm64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg) | [`.msi`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi) · [`.exe`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.exe) | [`.AppImage`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage) · [`.deb`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.deb) | [`.apk`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk) · [`.sha256`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk.sha256) |
| [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-arm64.tar.gz) · [CLI x86_64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-x86_64.tar.gz) | [CLI `.zip`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-windows-x86_64.zip) | [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-x86_64.tar.gz) · [CLI ARM64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-arm64.tar.gz) | [`SHA256SUMS.txt`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/SHA256SUMS.txt) |

> [!IMPORTANT]
> **Escritorio en macOS** · En macOS, compara primero el SHA-256 del DMG con `SHA256SUMS.txt` de la misma versión. El DMG no está firmado. Tras montarlo, ejecuta `codesign --verify --deep --strict` sobre la `.app` que contiene. La app y sus dos ejecutables solo tienen firmas ad-hoc, sin firma de Apple Developer ID ni notarización de Apple. Estas firmas no acreditan la identidad del desarrollador ni garantizan que Gatekeeper permita la ejecución.
>
> El script comprueba el DMG con `SHA256SUMS.txt` antes de montarlo y conserva tu configuración. Consulta la [verificación en macOS](docs/deployment.md#macos-desktop-dmg).
> ```sh
> curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- --desktop v0.14.22
> ```

> [!TIP]
> **Buscar actualizaciones** — Ejecuta `magpie-rust update` en la terminal. En la aplicación de escritorio, abre **Ajustes → Actualizaciones**. En Android, pulsa **Check for updates**. Desactiva la comprobación automática con `magpie-rust update --auto off`, con `MAGPIE_RUST_NO_UPDATE_CHECK=1` o desde la aplicación.

> [!NOTE]
> **Nota:** la demo interactiva del sitio, los GIF y las capturas de escritorio usan datos simulados o de prueba y nunca tocan tu equipo ni envían solicitudes de pago. Para probar la pasarela real contra servidores HTTP simulados locales, consulta [Pruebas locales](docs/migration.md#try-it-locally).

## Conectar clientes y restaurar su configuración

La pasarela puede mostrar la lista de modelos configurados y sustituir el nombre del grupo por el modelo elegido.

La aplicación y la CLI comparten la configuración. Cierra los clientes antes de conectar. Se crean una copia .magpie-rust.bak y una marca .magpie-rust.json por archivo. Al desconectar se restaura el original exacto o se elimina el archivo nuevo. Integra a mano los cambios posteriores. doctor comprueba el puerto, la latencia TCP y los clientes. Usa --home DIR para aislar la prueba.

```sh
magpie-rust init --upstream http://127.0.0.1:8080
magpie-rust connect all
magpie-rust doctor
magpie-rust serve --anthropic-upstream http://127.0.0.1:8081 --openai-upstream http://127.0.0.1:8082 --fallback http://127.0.0.1:8083,http://127.0.0.1:8084
```

`magpie-rust connect <claude|codex|opencode|all>` · `magpie-rust disconnect <claude|codex|opencode|all>` · `magpie-rust doctor --home DIR`

| CLI | Variable de entorno | API |
| --- | --- | --- |
| `--anthropic-upstream` | `MAGPIE_RUST_ANTHROPIC_UPSTREAM` | /v1/messages |
| `--openai-upstream` | `MAGPIE_RUST_OPENAI_UPSTREAM` | /v1/responses · /v1/responses/* · /v1/chat/completions · /v1/models |
| `--fallback` | `MAGPIE_RUST_FALLBACK_UPSTREAMS` | URL,URL |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | Clave independiente solo para Anthropic (CLI/entorno, nunca en `magpie-rust.env`) |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | Clave independiente solo para OpenAI (CLI/entorno, nunca en `magpie-rust.env`) |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | Permite conmutación de POST con `Idempotency-Key` no vacío |

Un fallo de conexión, 429 o agotamiento explícito de cuota (402/422) puede activar un respaldo. Para POST con 5xx o tiempo de espera ambiguo, usa --shared-idempotency con Idempotency-Key compartida o activa --failover-on-5xx. Reenviar puede generar cargos.

`GET /api/status` → `upstreams`, `current_upstream`, `failover_count`, `failovers` · [CLI / Desktop](docs/architecture.md)


- **Límites de uso** — Limita los bytes del cuerpo por solicitud y el total de bytes y solicitudes por X-Magpie-Task-Id. La respuesta HTTP 400 (413 si el cuerpo de un POST de Messages, Chat Completions o Responses es demasiado grande) indica en error.message qué opción ajustar e incluye reason, estimate y limit.
- **Bloqueo de duplicados** — Si se supera el límite del intervalo, se bloquean antes del envío las solicitudes con el mismo método, ruta, consulta, credenciales, tarea y cuerpo (duplicate_request).
- **JSON / SSE** — JSON y SSE conservan el orden de los bytes. Si tool_calls termina sin datos incrementales de herramientas o se corta la conexión, el flujo termina con un error. No se reintenta un flujo iniciado.

> Los límites cuentan solicitudes y bytes del cuerpo. Los bytes de salida y los tokens declarados solo sirven para estadísticas. Las estimaciones no indican importes facturados ni ahorros. La memoria se borra al reiniciar. Máximo de 4096 tareas y 4096 resúmenes activos. Sin autenticación integrada ni balanceo.



<a id="start"></a>

## Inicio rápido

### 1. Instalar

Linux x86_64 · macOS arm64 — El instalador verifica la última versión con .sha256 y la instala en ~/.local/bin.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
magpie-rust --version
```

Si hace falta, añade `~/.local/bin` con el `export PATH=...` indicado. Para fijar la versión usa `... | sh -s -- v0.14.22`

Windows x86_64 — Descarga el ZIP y .sha256 y verifica con Get-FileHash. [Despliegue](docs/deployment.md#install-a-github-release)

Compilar con Rust estable y Cargo — `cargo install --locked --git https://github.com/wnzai/magpie-rust`

### 2. Configurar e iniciar

```sh
magpie-rust init --upstream https://api.anthropic.com   # or https://api.openai.com, or http://127.0.0.1:8080
magpie-rust serve
```

`magpie-rust init` escribe `~/.config/magpie-rust/magpie-rust.env`, el perfil de Codex y la configuración de OpenCode en el mismo directorio e indica los pasos siguientes. Omite `/v1` en la URL base porque los clientes ya envían `/v1/...`. `magpie-rust serve` registra una línea JSON en stderr por solicitud.

`http://127.0.0.1:8787` · `curl http://127.0.0.1:8787/healthz` — GET /healthz devuelve 200 ok si la pasarela funciona. No comprueba el servidor de destino ni las credenciales.

La pasarela puede mostrar la lista de modelos configurados y sustituir el nombre del grupo por el modelo elegido.



### 3. Conectar clientes

Usa solo destinos de confianza. Cada servidor al que se intenta conectar recibe el cuerpo original y Authorization o x-api-key. Sin telemetría.

**Claude Code** (Anthropic Messages API, `x-api-key`)

```sh
export ANTHROPIC_BASE_URL=http://127.0.0.1:8787
export ANTHROPIC_API_KEY=sk-ant-...        # sent as x-api-key
claude
```

**Codex** (OpenAI Responses API, `Authorization: Bearer`)

Copia el perfil generado en el directorio de configuración de Codex.

```sh
cp ~/.config/magpie-rust/codex.config.toml "${CODEX_HOME:-$HOME/.codex}/magpie-rust.config.toml"
export OPENAI_API_KEY=sk-...
codex --profile magpie-rust
```

`codex.config.toml`

```toml
model = "gpt-5.5"
model_provider = "magpie-rust"

[model_providers.magpie-rust]
name = "Magpie-Rust"
base_url = "http://127.0.0.1:8787/v1"
env_key = "OPENAI_API_KEY"
wire_api = "responses"
```

**OpenCode** (OpenAI Chat Completions, `Authorization: Bearer`)

```sh
export OPENAI_API_KEY=sk-...
OPENCODE_CONFIG=~/.config/magpie-rust/opencode.json opencode
```

También puedes integrar `provider.magpie-rust` en el archivo `opencode.json` del proyecto.

```json
{
  "$schema": "https://opencode.ai/config.json",
  "provider": {
    "magpie-rust": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "Magpie-Rust",
      "options": { "baseURL": "http://127.0.0.1:8787/v1", "apiKey": "{env:OPENAI_API_KEY}" },
      "models": { "gpt-5.5": { "name": "gpt-5.5" } }
    }
  },
  "model": "magpie-rust/gpt-5.5"
}
```

Con `magpie-rust init --model <name>` elige un modelo disponible en el destino para Codex y OpenCode. Se verificó un turno en streaming con llamada a herramienta por cliente contra un servidor simulado local.

2026-12-22 · Claude Code 2.1.332 · codex-cli 0.179.0 · opencode 1.19.6 · [`tests/clients.rs`](tests/clients.rs)

### Límites por tarea

`X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` — El ID y las credenciales aíslan cada tarea. Sin ID siguen vigentes el límite individual y el bloqueo de duplicados. Envía la cabecera una sola vez.

| CLI | X-Magpie-Task-Id |
| --- | --- |
| Claude Code | `export ANTHROPIC_CUSTOM_HEADERS='X-Magpie-Task-Id: refactor-42'` |
| Codex | `[model_providers.magpie-rust]`: `http_headers = { "X-Magpie-Task-Id" = "refactor-42" }` |
| OpenCode | `provider.magpie-rust.options`: `"headers": { "X-Magpie-Task-Id": "refactor-42" }` |

### Docker

Compose solo publica en la interfaz local del host (127.0.0.1:8787). Elige un destino accesible desde el contenedor. Añade autenticación y TLS antes de exponer la pasarela al exterior.

```sh
git clone https://github.com/wnzai/magpie-rust.git && cd magpie-rust
MAGPIE_RUST_UPSTREAM=https://api.anthropic.com docker compose up --build
curl --fail http://127.0.0.1:8787/healthz
```

[Despliegue](docs/deployment.md) · [Plataformas compatibles](docs/support-matrix.md) · [Arquitectura](docs/architecture.md)

## Extensiones, MCP y host local opcional de Bun

Magpie-Rust separa claramente tres modos de ejecución, todos opcionales bajo demanda:

- **Nativo en Rust / Tauri (por defecto, sin Bun ni Node):** pasarela HTTP, guardia nativa [`block-patterns`](docs/block-patterns.md), enrutador stdio [`mcp serve`](docs/mcp.md) (arranca vacío, política por cliente `--allow`/`--limit`, `mcp doctor --probe` de solo lectura, bloqueo por cambios `mcp pin`), [`mcp hub`](docs/mcp-hub.md) loopback opcional (archivos de token por cliente, limpieza `--idle`, `--share-stateless` explícito), descubrimiento [`--on-demand`](docs/mcp-on-demand.md) (`find_tools` + actualización de `tools/list`), enlace sin conflictos [`mcp-client`](docs/mcp-client.md) para 6 clientes y pestaña **Extensions** en Desktop ([`desktop-extensions.md`](docs/desktop-extensions.md)).
- **Host local opcional de Bun (`plugin host`, desactivado por defecto):** usa un binario Bun instalado aparte (con permisos del usuario del SO, no es un sandbox; sin descargas automáticas ni tienda en línea). Exige `inspect` → `trust --sha256` (registrado desactivado) → `enable` y permite cambiar o revertir versiones sin actualizar Magpie-Rust (`unpack`/`update`/`rollback --accept`). Admite plugins de herramientas OpenCode revisados (`plugin host mcp`, `--reuse-idle-ms` opcional sin estado), proveedores Chat/Responses/SSE con clave API u OAuth compatible (`plugin host serve`), verificación sin conexión `cases.json` (`check-middleware`) y middleware en primer plano para `POST /v1/chat/completions` (`serve --middleware`).
- **Puente loopback de Magpie original (`plugin discover`/`add`):** mantén Magpie original activo solo si necesitas métodos de acceso no compatibles, cuentas/actualizaciones gestionadas, hooks completos `moejs`/`magpie.hooks`, páginas GUI o sincronización de Library ([`plugin-bridge.md`](docs/plugin-bridge.md)).
- **Límites de aprobación y OpenWork:** `mcp-client` nunca escribe marcas de autoaprobación (Claude `.mcp.json` queda pendiente de aprobación, Codex exige proyecto de confianza, Gemini omite `trust` y `mcp-client deskdive-guide` conserva la confirmación local HUD `Confirm` de DeskDive). OpenWork requiere `--project <WORKSPACE>` con formato plano `mcp`, no modifica `runtime.sqlite`, rechaza UTF-8 BOM y mezclas plano/anidado; ejecuta **Reload engine** en OpenWork tras editar.

[Enrutador MCP](docs/mcp.md) · [Enlace de clientes y OpenWork](docs/mcp-client.md) · [MCP Hub loopback](docs/mcp-hub.md) · [Herramientas bajo demanda](docs/mcp-on-demand.md) · [Plugins y middleware Bun](docs/plugin-host.md) · [Host de proveedor Bun](docs/plugin-provider-host.md) · [Reutilización de workers](docs/plugin-reuse-experiment.md) · [Puente Magpie original](docs/plugin-bridge.md) · [Panel Desktop Extensions](docs/desktop-extensions.md)

<a id="desktop"></a>

## Magpie-Rust Desktop

[`app/`](app/) — La aplicación Tauri 2 inicia y detiene el mismo binario magpie-rust, configura como magpie-rust init, permite copiar comandos y ajustar límites e intervalos de detección. Su pestaña **Extensions** ([`desktop-extensions.md`](docs/desktop-extensions.md)) funciona sin conexión incluso antes de configurar un upstream, muestra la visibilidad de los backends MCP en los 6 clientes y cambios de confianza de plugins locales (sin exponer secretos, `argv` ni rutas locales de código), exige confirmación en línea antes de activar o desactivar y ejecuta `mcp doctor --probe` solo al hacer clic (solo lista de herramientas, sin invocaciones). Cada segundo, el panel consulta GET /api/status para mostrar cuotas, conectividad, latencia p50/p99 y solicitudes recientes. Las bloqueadas aparecen en rojo con el motivo. Sigue el tema del sistema y ofrece ocho idiomas en la barra superior.

<table><tr>
<td width="78%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dashboard-dark.png" />
  <img src="docs/screenshots/app-dashboard-light.png" alt="Magpie-Rust Desktop v0.12.3, interfaz real renderizada con datos de estado simulados (no es una ejecución de pago): conexión reversible de clientes, historial de conmutación, presupuestos por tarea y solicitudes bloqueadas en local." width="100%" />
</picture></td>
<td width="22%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.png" />
  <img src="docs/screenshots/phone-light.png" alt="Corte móvil: pausa nuevas solicitudes desde tu teléfono (mock.local)" width="100%" />
</picture></td>
</tr></table>

<sub>Magpie-Rust Desktop v0.12.3, interfaz real renderizada con datos de estado simulados (no es una ejecución de pago): conexión reversible de clientes, historial de conmutación, presupuestos por tarea y solicitudes bloqueadas en local.</sub>

[Magpie-Rust Desktop v0.14.22](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · macOS arm64 (`.dmg`) · Windows x64 (`.msi`, `.exe`) · Linux x64 (`.AppImage`, `.deb`)

Consulta la [verificación en macOS](docs/deployment.md#macos-desktop-dmg). Los instaladores de Windows no están firmados y SmartScreen puede mostrar advertencias.

### Compilación local

```sh
cargo build --release --locked
mkdir -p app/src-tauri/binaries
cp target/release/magpie-rust "app/src-tauri/binaries/magpie-rust-$(rustc -vV | sed -n 's/host: //p')"
cd app && npm ci && npx tauri build
```

`npm test` (Vitest) · `npm run screenshots` — Prueban la interfaz sin abrir ventanas, con Chrome sin interfaz y datos simulados para las capturas. En `app/src-tauri`, `cargo test` comprueba inicialización, arranque, estado y parada del binario real.

### `GET /api/status`

Tanto el cliente como `Host` deben ser de bucle local. En caso contrario devuelve `403` para evitar la revinculación DNS. Excluye claves, cuerpos, consultas y texto del modelo. Sondeo TCP cada 10 s, latencia solo de solicitudes reenviadas e historial de las últimas 200.

- `version`, `uptime_s`, `config` (`listen`, `upstream`, Límites de uso)
- `upstream` → `reachable`, `target`, `connect_ms`, `error`
- `latency` → `samples`, `p50_ms`, `p99_ms`
- `tasks` → ID → `requests`, `input_bytes` (`used` / `limit` / `remaining`), `output_bytes`, `model_tokens`
- `recent_requests` → `method`, `path`, `status`, `duration_ms`, `blocked`, `reason`, `task`
- `providers`, `groups`, `profiles`, `active_profile`, `agent_routes`, `gate`, `usage_ledger` → pool de proveedores, grupos de failover, perfiles, rutas por agente, estado del interruptor y registro de uso (nunca claves de API)

<a id="help"></a>

## Solución de problemas

Se usa 400 porque los clientes interpretan 429 como limitación de frecuencia y reintentan u ocultan el motivo. `x-should-retry: false` · HTTP 400 / 413 / 502

| stderr / HTTP | Causa y solución |
| --- | --- |
| `magpie-rust: no upstream configured. Run magpie-rust init --upstream <URL> ...` | Falta la configuración. `magpie-rust init --upstream <URL>` · `MAGPIE_RUST_UPSTREAM` |
| `magpie-rust: 127.0.0.1:8787 is already in use, probably by another magpie-rust ...` | Puerto ocupado. Detén el otro proceso o cambia el puerto y la URL del cliente. `--listen 127.0.0.1:<port>` |
| `drop the trailing /v1: clients already send /v1/... paths` | Quita el sufijo `/v1`. `--upstream` |
| `upstream_unreachable` · stderr → `502 Magpie-Rust: could not connect to the upstream ...` | Inicia el servidor o corrige su URL. Para reintentar `--upstream` · `--retries 2 --max-attempts 3` |
| `413 Magpie-Rust: request body is N bytes, over the per-request limit of 33554432 ...` | Otras rutas devuelven 400. Resume la conversación o eleva el límite (primer turno de Claude Code ≈ 90 KB). `--max-request-bytes` ≤ 64 MiB |
| `400 Magpie-Rust: this task already used its 32 requests ...` / `... over its limit of ...` | Cuota agotada. Usa un ID nuevo o aumenta los límites. `X-Magpie-Task-Id` · `--max-task-requests` / `--max-task-input-bytes` |
| `400 Magpie-Rust: identical request #4 inside the duplicate window ...` | Cuatro envíos idénticos en 2 s. Revisa el bucle de reintentos, aumenta el límite o desactiva la detección. `--max-identical-requests` / `--duplicate-window-ms 0` |
| `400 Magpie-Rust: X-Magpie-Task-Id must be sent once, as 1-64 characters ...` | Corrige el valor y evita repetir la cabecera. `X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` |

<a id="performance"></a>

## Rendimiento

Mide la sobrecarga de reenvío local nativo en tu propio hardware y compilación (excluye inferencia del modelo, puentes entre protocolos, interfaz de escritorio y Companion):

```sh
cargo build --release --locked
cargo run --release --locked --example overhead -- target/release/magpie-rust
```

El banco de pruebas [`examples/overhead.rs`](examples/overhead.rs) ejecuta un servidor HTTP simulado local en el mismo proceso con respuesta inmediata (~4 KiB de cuerpo JSON con `x-api-key` y un flujo SSE de estilo Anthropic con 20 deltas de texto enviados en un bloque por evento) y compara las solicitudes directas frente al paso por Magpie-Rust: 200 solicitudes de calentamiento y 2.000 secuenciales con los valores predeterminados para latencia, y 32 conexiones simultáneas durante 5 s con `--duplicate-window-ms 0` para rendimiento (el detector de duplicados predeterminado admite 4.096 cuerpos distintos por ventana de 2 s y responde con `duplicate_tracker_capacity`). Los resultados dependen del hardware, el sistema operativo y la compilación.

**Mediciones históricas publicadas:** [Mediciones locales v0.4.0](docs/releases/v0.4.0.md#local-measurements) · [Verificación local v0.5.0](docs/releases/v0.5.0.md#local-verification) · [Verificación macOS arm64 v0.9.1 (4.6 MiB RSS en reposo)](docs/releases/v0.9.1.md#local-verification-macos-arm64)

**Tamaño de la CLI** · Tamaños de los archivos CLI para macOS arm64 en bytes y proporción redondeada. Compara el binario extraído con el ejecutable independiente de Magpie.

[yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) (116,520,098 B) ÷ [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) (7,045,040 B ≈ 6.7 MiB) ≈ 17× · [Tamaño de la CLI](docs/migration.md#cli-size-check)

## Ajustes

Prioridad de mayor a menor — CLI → `MAGPIE_RUST_*` → `$MAGPIE_RUST_CONFIG` (`~/.config/magpie-rust/magpie-rust.env`, `KEY=VALUE`) · `magpie-rust serve --help`

| Opción | Variable de entorno | Valor predeterminado |
| --- | --- | --- |
| `--listen` | `MAGPIE_RUST_LISTEN` | `127.0.0.1:8787` |
| `--upstream` | `MAGPIE_RUST_UPSTREAM` | obligatoria |
| `--upstream-proxy` | `MAGPIE_RUST_UPSTREAM_PROXY` | `off` (por defecto directo; `env` usa `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY` o una URL `http://`/`https://`, sin SOCKS, loopback siempre directo, persistente con `up`) |
| `--max-request-bytes` | `MAGPIE_RUST_MAX_REQUEST_BYTES` | 33,554,432 (32 MiB) |
| `--max-task-requests` | `MAGPIE_RUST_MAX_TASK_REQUESTS` | 32 |
| `--max-task-input-bytes` | `MAGPIE_RUST_MAX_TASK_INPUT_BYTES` | 8,388,608 |
| `--duplicate-window-ms` | `MAGPIE_RUST_DUPLICATE_WINDOW_MS` | 2,000 (0 desactiva) |
| `--max-identical-requests` | `MAGPIE_RUST_MAX_IDENTICAL_REQUESTS` | 3 |
| `--max-attempts` | `MAGPIE_RUST_MAX_ATTEMPTS` | 1 |
| `--retries` | `MAGPIE_RUST_RETRIES` | 0 |

## Privacidad y límites

- Los registros JSON de stderr (request, response_usage) omiten consultas, cuerpos, instrucciones, texto del modelo, credenciales e identificadores originales de tarea.
Un fallo de conexión, 429 o agotamiento explícito de cuota (402/422) puede activar un respaldo. Para POST con 5xx o tiempo de espera ambiguo, usa --shared-idempotency con Idempotency-Key compartida o activa --failover-on-5xx. Reenviar puede generar cargos.
- Se analiza hasta 1 MiB de JSON sin comprimir para medir el uso. Cada evento SSE admite hasta 1 MiB. El SSE comprimido devuelve unsupported_sse_encoding.
- HTTP → `x-magpie-estimate-bytes`, `x-magpie-limit-bytes` · `X-Magpie-Task-Id` → `x-magpie-task-requests`, `x-magpie-task-input-bytes`
- HTTP 400 → `request_bytes_exceeded`, `task_requests_exceeded`, `task_input_bytes_exceeded`, `duplicate_request`, `duplicate_tracker_capacity`
- HTTP 413 → `request_bytes_exceeded` en POST de Messages, Chat Completions y Responses
- [简体中文](README.zh-CN.md)

## Pruebas

```sh
cargo test --offline --locked
```

Una vez instaladas las dependencias, las pruebas locales reproducen solicitudes reales sin modelo ni conexión a internet. [`tests/gateway.rs`](tests/gateway.rs) · [`tests/clients.rs`](tests/clients.rs)

## Sitio estático y regeneración de recursos

[`site/`](site/index.html) · [`languages.js`](site/languages.js) · [GitHub Pages](.github/workflows/pages.yml) · [`assets/`](assets) · [`social-preview.png`](assets/social-preview.png)

Sin fuentes externas, scripts de terceros ni rastreadores.

[Image 2.5](assets) · [`brand/`](assets/brand) · `social-preview.png` · `demo-light.gif` · `demo-dark.gif`

- `python3 scripts/brand/hero.py`
- `python3 assets/brand/src/build.py` ([assets/brand](assets/brand/README.md))
- `python3 -I scripts/brand/demo.py target/release/magpie-rust assets/demo.svg`

## Preguntas frecuentes (FAQ)

<details>
<summary><strong>¿<code>magpie-rust connect</code> dañará o sobrescribirá mi configuración de Claude Code, Codex u OpenCode? ¿Cómo la restauro?</strong></summary>

No. Antes de modificar cualquier archivo, `magpie-rust connect` guarda una copia exacta `.magpie-rust.bak` junto con un marcador `.magpie-rust.json` (cierra primero los clientes). Ejecutar `magpie-rust disconnect all` restaura byte a byte los archivos originales o elimina los archivos nuevos. Si editaste el archivo manualmente después de conectar, Magpie-Rust te avisará en lugar de sobrescribir tus cambios.

</details>

<details>
<summary><strong>¿El puente OpenAI ↔ Anthropic o la conmutación 503 mezclan o filtran mis claves de API?</strong></summary>

Nunca. Las rutas del mismo protocolo reenvían tu `Authorization` o `x-api-key` original únicamente al upstream correspondiente. Los puentes entre protocolos (`/bridge/v1/*`) y la conmutación `503` **jamás** envían las credenciales de un proveedor a otro: exigen claves independientes mediante `--anthropic-api-key` (`MAGPIE_RUST_ANTHROPIC_API_KEY`) o `--openai-api-key` (`MAGPIE_RUST_OPENAI_API_KEY`) solo por CLI o entorno. Ninguna clave se escribe en `magpie-rust.env`, `/api/status` ni en los registros de stderr.

</details>

<details>
<summary><strong>¿El corte móvil necesita un servidor en la nube o una cuenta?</strong></summary>

No. Funciona únicamente en tu red LAN local mediante HTTPS (`companion.py` en `:9443`) con un certificado de confianza en el móvil y un código QR o enlace de un solo uso (sesión `HttpOnly` de 24 horas, sin claves de proveedores en el teléfono). La pasarela permanece en `127.0.0.1:8787` y el acompañante es de solo lectura salvo que actives explícitamente `--control-dir`.

</details>

<details>
<summary><strong>¿Por qué mantener un alcance más compacto que Magpie?</strong></summary>

La pasarela puede mostrar la lista de modelos configurados y sustituir el nombre del grupo por el modelo elegido.

</details>

<details>
<summary><strong>¿Por qué los bloqueos locales devuelven HTTP 400 en lugar de 429?</strong></summary>

Claude Code, Codex y OpenCode interpretan `429` como una limitación temporal del upstream y reintentan u ocultan el motivo. Devolver `400` con `x-should-retry: false` detiene el bucle al instante e indica el parámetro exacto que puedes ajustar. El binario (`magpie-rust`), el directorio `~/.config/magpie-rust/` y el sufijo `.magpie-rust.bak` están unificados con migración automática en el primer arranque.

</details>

## Documentación

| Documento | Contenido |
| --- | --- |
| [Notas de la versión (`v0.14.23`)](docs/releases/v0.14.23.md) | Enrutador/Hub MCP nativo, `--on-demand`/`pin`/`probe`, `mcp-client` + OpenWork, Desktop Extensions, host Bun opcional, verificación de uso y reversión |
| [Registro de cambios (`CHANGELOG`)](CHANGELOG.md) | Historial completo versión por versión |
| [Guía de migración](docs/migration.md) | Modos de ejecución, comparación (`v0.14.11` vs `yetone/magpie v0.1.7847`), pruebas locales, reversión y tamaño de la CLI |
| [Enrutamiento MCP y Hub](docs/mcp.md) | Enrutador stdio, políticas por cliente, `--probe`, `pin`, [Hub loopback](docs/mcp-hub.md) y [descubrimiento bajo demanda](docs/mcp-on-demand.md) |
| [Enlace de clientes MCP y OpenWork](docs/mcp-client.md) | Enlace/reversión sin conflictos `mcp-client` para 6 clientes (incluido OpenWork) y ejemplos opcionales de DeskDive |
| [Plugins y middleware locales con Bun](docs/plugin-host.md) | Host Bun opcional de herramientas, `unpack`/`update`/`rollback`, middleware Chat, [host de proveedores](docs/plugin-provider-host.md), [reutilización de workers](docs/plugin-reuse-experiment.md) y [puente original](docs/plugin-bridge.md) |
| [Panel Desktop Extensions](docs/desktop-extensions.md) | Interfaz de extensiones sin conexión, confirmación en línea, comprobación bajo clic y contrato CLI |
| [Arquitectura](docs/architecture.md) | Flujo de solicitudes, protecciones, límites de puente y compuerta de pausa |
| [Guía de despliegue](docs/deployment.md) | Binarios precompilados, Docker Compose, comprobaciones de salud y aislamiento |
| [Matriz de soporte](docs/support-matrix.md) | Plataformas verificadas, versiones de clientes y cobertura |
| [Firma de Android](mobile/android/SIGNING.md) | Firma sin conexión del APK, huella del certificado fijado y verificación de checksum |
| [Política de seguridad](SECURITY.md) | Modelo de amenazas, aislamiento de credenciales y reporte de vulnerabilidades |
| [Guía de contribución](CONTRIBUTING.md) | Flujo de desarrollo, convenciones y lista de verificación para PR |

## Contribución y comunidad

Las contribuciones son bienvenidas: nuevos adaptadores de conexión para más clientes de programación con IA, pruebas de borde de traducción entre protocolos y SSE, o mejoras en la documentación en los 8 idiomas.

Antes de abrir un pull request, ejecuta las comprobaciones locales:

```sh
cargo fmt --check && cargo test --locked
```

- Comparte tu configuración o abre un debate en [GitHub Discussions](https://github.com/wnzai/magpie-rust/discussions).
- Reporta errores o sugiere mejoras en [GitHub Issues](https://github.com/wnzai/magpie-rust/issues).
- [Informar de un problema](https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml) · [Proponer una función](https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml) · [PR abiertas](https://github.com/wnzai/magpie-rust/pulls)
- Consulta [`CONTRIBUTING.md`](CONTRIBUTING.md) para ver las pautas completas.

## Proyectos relacionados y agradecimientos

> Magpie-Rust es un proyecto independiente en Rust sin afiliación ni respaldo de [yetone/magpie](https://github.com/yetone/magpie).

Más proyectos de [@wnzai](https://github.com/wnzai):

- **[UnRattle](https://github.com/wnzai/unrattle)** ([unrattle.online](https://unrattle.online/)) — Convierte Anthropic Rattle (`.rt`) en proyectos Rust Cargo idiomáticos en milisegundos (WASM en navegador + CLI offline).
- **[Curtain](https://github.com/wnzai/curtain)** — Observa y enmascara lo que ven los agentes de control en tu pantalla Mac.
- **[Parachute](https://github.com/wnzai/parachute)** — Censura automáticamente textos y capturas privadas en local antes de enviarlos a la IA y detecta inyecciones ocultas.
- **[PortaPlug](https://github.com/wnzai/portaplug)** — Convierte y ejecuta plugins de OpenAI/Codex en Claude Code, Cursor y OpenCode.

Comunidad · [LINUX DO](https://linux.do/)

[Más herramientas ↗](https://github.com/wnzai) · [PixelPatch](https://github.com/wnzai/pixelpatch) · [Kerf3D](https://github.com/wnzai/kerf3d)

## ⭐ Star History

<a href="https://www.star-history.com/?repos=wnzai%2Fmagpie-rust&type=date&legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=wnzai/magpie-rust&type=date&theme=dark&legend=top-left" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=wnzai/magpie-rust&type=date&legend=top-left" />
    <img alt="Star History Chart for wnzai/magpie-rust" src="https://api.star-history.com/chart?repos=wnzai/magpie-rust&type=date&legend=top-left" />
  </picture>
</a>

---

<div align="center">

### **¿Te resultó útil? ¡Déjanos una ⭐ Star en GitHub!**

[![Star Magpie-Rust](https://img.shields.io/github/stars/wnzai/magpie-rust?style=for-the-badge&color=2563EB&labelColor=0B0B0E&label=Star%20Magpie-Rust)](https://github.com/wnzai/magpie-rust)

<sub>Licencia MIT · Rust puro · Cero telemetría · Proyecto independiente (sin afiliación con yetone/magpie) · <a href="https://github.com/wnzai">@wnzai</a></sub>

</div>

## Licencia

[MIT](LICENSE)
