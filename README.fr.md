<div align="center">

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Español](README.es.md) · [Deutsch](README.de.md) · **Français**

<a href="https://wnzai.github.io/magpie-rust/?lang=fr">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mark-dark.svg" />
  <img src="assets/brand/mark.svg" width="88" height="88" alt="Magpie-Rust" />
</picture>
</a>

<h1>Magpie-Rust</h1>

**Une ceinture de sécurité en Rust pour vos agents de programmation.**

<a href="https://wnzai.github.io/magpie-rust/?lang=fr#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
  <img src="assets/banner-light.svg" width="100%" alt="Magpie-Rust · Une ceinture de sécurité en Rust pour vos agents de programmation. 429 → 200 · MCP" />
</picture>
</a>

### **Deux heures du matin. Claude Code reçoit un `429` et un autre agent tourne en boucle.**

Donnez la priorité à votre abonnement et gardez une clé API en secours. Limitez les requêtes par tâche et suspendez les nouvelles requêtes depuis votre téléphone.

**CLI** `7.78 MiB` · **Au repos**&nbsp;`5.4 MiB` · **JSON**&nbsp;`+62 µs p50`

<p><sub>Mesure locale · macOS arm64 · <a href="docs/benchmarks.json">v0.14.11 ↗</a></sub></p>

[![Stars](https://img.shields.io/github/stars/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust) [![Release](https://img.shields.io/github/v/release/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/wnzai/magpie-rust/ci.yml?style=flat-square&labelColor=24292f&color=16825d)](https://github.com/wnzai/magpie-rust/actions/workflows/ci.yml) [![Downloads](https://img.shields.io/github/downloads/wnzai/magpie-rust/total?style=flat-square&labelColor=24292f&color=485567)](https://github.com/wnzai/magpie-rust/releases) [![License MIT](https://img.shields.io/badge/license-MIT-0B0B0E?style=flat-square&labelColor=24292f)](LICENSE)

**[▶ Simuler une erreur 429](https://wnzai.github.io/magpie-rust/?lang=fr#live-demo)** · **[🌐 Site web](https://wnzai.github.io/magpie-rust/?lang=fr)** · **[macOS](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg)** · **[Windows](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi)** · **[Linux](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage)** · **[Android](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk)**

**[Essayer MCP avec Calc](docs/calc-quickstart.md) · [Premier lancement et alertes](docs/first-run.md)**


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

<a href="https://wnzai.github.io/magpie-rust/?lang=fr#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.gif" />
  <img src="docs/screenshots/demo-light.gif" width="900" alt="Scène interactive Magpie-Rust (simulée) : agents liés à provider/model, basculement de groupe sur 429, changement de profil, barres de quota, blocage des boucles et bouton PAUSE du téléphone." />
</picture>
</a>


<p>Démo simulée de la scène du site (aucune connexion locale, aucun appel payant) — <a href="https://wnzai.github.io/magpie-rust/?lang=fr#live-demo">essayez-la dans votre navigateur ↗</a></p>

<p>Magpie-Rust est un projet indépendant en Rust, sans affiliation ni approbation de <a href="https://github.com/yetone/magpie">yetone/magpie</a>.</p>

</div>

### Pourquoi choisir Magpie-Rust

Utilisez des clés API, des modèles locaux ou des comptes OAuth compatibles avec Claude Code, Codex, OpenCode et Gemini CLI.

| Besoin | 🦀 **Magpie-Rust** | Essayer |
| :--- | :--- | :--- |
| **Un seul fournisseur** | Modifiez un fournisseur sans renvoyer la configuration des autres. | [`provider update`](docs/provider-edit.md) |
| **Extensions existantes** | Vérifiez le code et son empreinte avant de donner votre accord. | [`plugin host inspect`](docs/plugin-host.md) |
| **Six clients MCP** | Prévisualisez les modifications avant la connexion. | [`mcp-client preview`](docs/mcp-client.md) |
| **Votre abonnement atteint sa limite** | Donnez la priorité à un abonnement compatible et gardez une clé API en secours. Le fournisseur de secours peut facturer les requêtes. | [429 → 200](https://wnzai.github.io/magpie-rust/?lang=fr#live-demo) |
| **L’agent tourne en boucle** | Bloquez les doublons et limitez le nombre de requêtes ou les octets en entrée par tâche avec `X-Magpie-Task-Id`. | [X-Magpie-Task-Id](docs/architecture.md) |
| **Pause depuis le téléphone** | Suspendez les nouvelles requêtes depuis le téléphone associé sur le même réseau local. Les requêtes en cours peuvent se terminer. | [Android](mobile/android/SIGNING.md) |

Un groupe peut essayer un fournisseur de secours après une erreur HTTP 429. Par défaut, un POST qui reçoit une erreur 503 n’est pas renvoyé à un autre fournisseur.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/showcase-dark.svg" />
  <img src="assets/showcase-light.svg" alt="Agents → magpie-rust sur 127.0.0.1:8787 → pool de fournisseurs avec basculement de groupe sur 429, pont OpenAI ↔ Anthropic et coupe-circuit mobile." width="960" />
</picture>

## MCP et extensions locales · v0.14.11

Connectez six clients MCP sans Bun. Installez Bun séparément pour exécuter des outils, fournisseurs de Chat ou middlewares que vous avez vérifiés.

**[→ Essayer Calc avec Claude Code ou OpenWork](docs/calc-quickstart.md)**

[MCP](docs/mcp.md) · [OpenWork](docs/mcp-client.md) · [Hub](docs/mcp-hub.md) · [Bun](docs/plugin-host.md) · [Desktop](docs/desktop-extensions.md)

<details>
<summary><strong>Exemples avec OpenWork et Calc</strong></summary>

- **MCP et câblage clients natif Rust/Tauri (sans Bun ni Node) :** routeur stdio vide par défaut (`mcp serve`), sessions HTTP loopback optionnelles (`mcp hub`), découverte `--on-demand`, `mcp doctor --probe` en lecture seule, blocage des dérives `mcp pin`, câblage sans conflit `mcp-client` pour 6 clients (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`, sans auto-approbation) et onglet **Extensions** hors ligne dans Desktop.
  ```sh
  magpie-rust mcp add local --client openwork -- /abs/path/to/server --stdio
  magpie-rust mcp doctor --probe local --json
  magpie-rust mcp-client preview openwork --project /abs/path/to/workspace
  ```
  [Routeur MCP](docs/mcp.md) · [Hub](docs/mcp-hub.md) · [À la demande](docs/mcp-on-demand.md) · [Câblage & OpenWork](docs/mcp-client.md) · [Desktop Extensions](docs/desktop-extensions.md)
- **Hôte local Bun optionnel (`plugin host`, désactivé par défaut) :** nécessite Bun installé séparément (privilèges utilisateur OS, pas de bac à sable). Validation par SHA-256 (`inspect` → `trust` → `enable`) et changement/retour arrière indépendants sans mettre à jour Magpie-Rust (`unpack`/`update`/`rollback`). Couvre les plugins d’outils OpenCode (`plugin host mcp`), les fournisseurs Chat/Responses/SSE avec clé API ou OAuth compatible (`plugin host serve`), les tests hors ligne `cases.json` (`check-middleware`) et le middleware au premier plan `POST /v1/chat/completions` (`serve --middleware`).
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
  [Plugins & middleware Bun](docs/plugin-host.md) · [Hôte fournisseur](docs/plugin-provider-host.md) · [Réutilisation des workers](docs/plugin-reuse-experiment.md)
- **Pont loopback Magpie d’origine :** conservez Magpie d’origine uniquement pour les connexions non prises en charge, les comptes/mises à jour gérés, les hooks complets `moejs`/`magpie.hooks`, les pages GUI ou la synchronisation Library. [Pont de plugins](docs/plugin-bridge.md)

</details>

Mise à jour, contrôle du registre et retour arrière : [notes de version v0.14.22](docs/releases/v0.14.22.md).

Après une mise à jour, status, doctor et up signalent une ancienne passerelle encore active. Redémarrez-la avec `magpie-rust down && magpie-rust up`. Sous Homebrew 7, exécutez `brew trust wnzai/tap` avant l’installation.

### Que peut-on migrer ?

Comparez Magpie-Rust v0.14.11 avec yetone/magpie v0.1.7847. Magpie-Rust propose un routeur/Hub MCP en Rust pur, le câblage `mcp-client` (dont OpenWork), l’onglet Desktop Extensions et un hôte local Bun optionnel pour les plugins d’outils, fournisseurs Chat et middlewares Chat vérifiés ; gardez Magpie pour les connexions non prises en charge, les hooks JS complets/`magpie.hooks`, les pages GUI, la synchronisation Library et le routage par intention.

Magpie-Rust v0.14.11 · yetone/magpie v0.1.7847 · [Sources](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md) · [Tests](docs/migration.md)

| Fonction | Couverture | Choix de migration |
| --- | --- | --- |
| Clés API et modèles | Équivalent | Importez les fournisseurs compatibles Anthropic Messages, OpenAI Chat et Responses, les groupes de clés, les listes de modèles et `quotaGroups`. Vérifiez les entrées ignorées. Modifiez un fournisseur dans l’application de bureau ou avec `provider update`. [↗](docs/provider-edit.md) |
| Configuration des clients | Partiel | Adaptateurs HTTP pour Claude Code, Codex, OpenCode et Gemini CLI ; câblage MCP sans conflit `mcp-client` pour 6 clients (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`, sans auto-approbation). Gardez Magpie pour les autres intégrations comme Pi. [↗](docs/mcp-client.md) |
| Groupes de routage | Partiel | Recréez des groupes à un seul niveau. Remplacez `order` par `failover` et `rotate` par `round-robin`. Vérifiez `usage` et `pace`. Pas de `smart`, de groupes imbriqués ou de classement par intention. |
| OAuth et abonnements | Partiel | Importez les identifiants de Codex, Claude ou Gemini. Vérifiez le modèle et le protocole. Gardez Magpie pour Copilot. |
| Plugins de fournisseur | Partiel | L’hôte Bun local accepte les clés API. Pour les plugins compatibles, connectez-vous avec `plugin host login`, puis lancez `plugin host serve --oauth` avec la session enregistrée. Test distinct avec autorisation simulée sur v0.14.13 macOS arm64 : `doubao-work`, `kimi-work`, `workbuddy`. [↗](docs/plugin-provider-host.md) · [↗](docs/plugin-bridge.md) |
| Middleware de passerelle | Partiel | Garde native `block-patterns`, vérification hors ligne `cases.json` (`check-middleware`) et Bun optionnel au premier plan `serve --middleware` (`request`/`response`/`both`/`event` sur loopback direct `POST /v1/chat/completions`, texte brut uniquement). Gardez Magpie pour `moejs`/réécriture d’arguments d’outils, autres protocoles et `magpie.hooks`. [↗](docs/block-patterns.md) · [↗](docs/plugin-host.md#gateway-middleware) |
| Outils et extensions | Partiel | L’hôte local Bun optionnel `plugin host mcp` exécute des plugins d’outils OpenCode vérifiés sur MCP stdio avec validation SHA-256 et `unpack`/`update`/`rollback` indépendant. `skills:read` est accordé explicitement avec `plugin host skills --help`; les adaptateurs d’agents intégrés et les pages hors ligne dépendent du paquet et de la plateforme. Il n’y a pas de session JS partagée ni d’extensions d’exécution. Consultez d’abord `magpie-rust plugin check --help` (main); un résultat détecté ne prouve pas que le plugin fonctionne. [↗](docs/plugin-host.md) |
| Plugins clients | Absent | Pas de synchronisation des plugins Claude ou des paquets Pi via Library. Gérez les extensions dans chaque client. |
| MCP et bibliothèque | Partiel | Routeur stdio natif Rust `mcp serve`, `mcp hub` loopback optionnel, `--on-demand`, `mcp doctor --probe`, `mcp pin`, `mcp-client` (6 clients dont OpenWork) et onglet Desktop Extensions. Sans OAuth MCP, transport SSE, partage MCP distant/LAN ni synchronisation Library/compétences. [↗](docs/mcp.md) · [↗](docs/mcp-hub.md) · [↗](docs/mcp-on-demand.md) |
| Partage et synchronisation | Partiel | Les clés LAN acceptent des plafonds journaliers de jetons et mensuels en USD (`mcp hub` reste strictement en boucle locale). Gardez Magpie pour la configuration distante et la synchronisation WebDAV ou S3. |

### Essayer un client

Fermez Claude Code. Prévisualisez l’importation et vérifiez les avertissements. Sauvegardez le registre, importez les fournisseurs compatibles et créez un groupe avec vos modèles. Les identifiants compatibles peuvent être copiés. Utilisez `--no-logins` pour les exclure.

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

La déconnexion restaure la configuration sauvegardée du client. Intégrez d’abord les modifications ultérieures. Le registre importé est conservé.

```sh
magpie-rust disconnect claude
```

Exécutez `magpie-rust down` uniquement si vous avez démarré la passerelle ici et qu’aucun autre client ne l’utilise.

> Importez les identifiants OAuth d’une CLI connectée avec `magpie-rust auth import codex` (ou `claude`, `gemini`). Les jetons sont stockés dans `~/.config/magpie-rust/magpie.json` (mode Unix 0600). Vérifiez l’état avec `magpie-rust auth status` et choisissez un modèle disponible pour votre compte, par exemple `magpie-rust codex codex-oauth/gpt-5.6-luna`.

<details>
<summary><strong>Ouvrir le simulateur ou tester en local</strong></summary>

### Tester une requête · Passerelle réelle avec serveurs simulés

Dans le test, `POST /v1/messages` avec le modèle `group/safe-g` est envoyé à `p1/m1`. En cas de 429, `p2/m2` renvoie 200 et `x-magpie-provider: p2`. En cas de 503, le client reçoit 503 et le serveur de secours ne reçoit rien. Un service payant peut entraîner des frais.

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
```

</details>

<details>
<summary><strong>Autres méthodes d’installation et exemple avec trois fournisseurs</strong></summary>

### Installation en une ligne

Sous Windows x64, téléchargez le ZIP de la CLI ou le MSI de bureau et vérifiez la somme de contrôle avant l’installation.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
```

```sh
# ajoutez vos comptes (clés uniquement en variables d’environnement)
magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY
magpie-rust provider add openai --api-key-env OPENAI_API_KEY
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
# un groupe de basculement entre forfaits
magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,openai/gpt-5.5,deepseek/deepseek-v4 routing=failover
# liez les agents, enregistrez la scène
magpie-rust claude group/opus-pool
magpie-rust codex deepseek/deepseek-v4
magpie-rust save work && magpie-rust use work
# démarrez, vérifiez, lisez le registre d’usage
magpie-rust up && magpie-rust doctor && magpie-rust quota
```

macOS arm64 / x86_64 · Linux x86_64. Le script vérifie le `.sha256` puis installe `magpie-rust` dans `~/.local/bin` (si absent du `PATH`, exécutez `export PATH="$HOME/.local/bin:$PATH"`). Windows : téléchargez le `.zip` depuis les Releases.

</details>

[Notes de version](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · [Tickets ouverts](https://github.com/wnzai/magpie-rust/issues) · [PR ouvertes](https://github.com/wnzai/magpie-rust/pulls) · [Contribuer](CONTRIBUTING.md) · **[⭐ Star](https://github.com/wnzai/magpie-rust)**

### 🤖 Ou laissez votre agent s’en charger

> Installe magpie-rust depuis github.com/wnzai/magpie-rust (via `brew trust wnzai/tap && brew install wnzai/tap/magpie-rust` ou le script vérifié), ajoute mes fournisseurs avec `magpie-rust provider add`, crée un groupe de basculement, attribue mon agent avec `magpie-rust claude group/<name>`, lance `magpie-rust up` et `magpie-rust doctor`, puis affiche `magpie-rust quota` sans requête payante.

### Téléchargements (v0.14.22)

| macOS | Windows | Linux | Coupe-circuit Android |
| :---: | :---: | :---: | :---: |
| [`.dmg` arm64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg) | [`.msi`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi) · [`.exe`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.exe) | [`.AppImage`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage) · [`.deb`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.deb) | [`.apk`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk) · [`.sha256`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk.sha256) |
| [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-arm64.tar.gz) · [CLI x86_64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-x86_64.tar.gz) | [CLI `.zip`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-windows-x86_64.zip) | [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-x86_64.tar.gz) · [CLI ARM64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-arm64.tar.gz) | [`SHA256SUMS.txt`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/SHA256SUMS.txt) |

> [!IMPORTANT]
> **Application de bureau sur macOS** · Sur macOS, comparez d’abord le SHA-256 du DMG à celui de `SHA256SUMS.txt` pour la même version. Le DMG est non signé. Après montage, exécutez `codesign --verify --deep --strict` sur la `.app` qu’il contient. L’app et ses deux exécutables ont uniquement des signatures ad-hoc, sans signature Apple Developer ID ni notarisation par Apple. Ces signatures ne prouvent pas l’identité du développeur et ne garantissent pas l’autorisation de Gatekeeper.
>
> Le script vérifie le DMG avec `SHA256SUMS.txt` avant le montage et conserve votre configuration. Voir la [vérification sur macOS](docs/deployment.md#macos-desktop-dmg).
> ```sh
> curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- --desktop v0.14.22
> ```

> [!TIP]
> **Rechercher des mises à jour** — Lancez `magpie-rust update` dans le terminal. Sur ordinateur, ouvrez **Paramètres → Mises à jour**. Sur Android, touchez **Check for updates**. Pour désactiver la recherche automatique, utilisez `magpie-rust update --auto off`, `MAGPIE_RUST_NO_UPDATE_CHECK=1` ou le réglage dans l’application.

> [!NOTE]
> **Note :** la démo interactive du site, les GIF et les captures desktop utilisent des données simulées et ne touchent jamais votre machine ni n’envoient de requêtes payantes. Pour tester la passerelle réelle avec des serveurs locaux simulés, voir [Tests locaux](docs/migration.md#try-it-locally).

## Connecter les clients et restaurer les paramètres

La passerelle peut fournir la liste des modèles configurés et remplacer le nom du groupe par le modèle sélectionné.

L’application et la CLI partagent la même configuration. Fermez les clients. La connexion crée une sauvegarde .magpie-rust.bak et un marqueur .magpie-rust.json par fichier. La déconnexion restaure l’original exact ou supprime le nouveau fichier. Fusionnez manuellement les modifications ultérieures. doctor vérifie le port, la latence TCP et les clients. Utilisez --home DIR pour isoler le test.

```sh
magpie-rust init --upstream http://127.0.0.1:8080
magpie-rust connect all
magpie-rust doctor
magpie-rust serve --anthropic-upstream http://127.0.0.1:8081 --openai-upstream http://127.0.0.1:8082 --fallback http://127.0.0.1:8083,http://127.0.0.1:8084
```

`magpie-rust connect <claude|codex|opencode|all>` · `magpie-rust disconnect <claude|codex|opencode|all>` · `magpie-rust doctor --home DIR`

| CLI | Variable d’environnement | API |
| --- | --- | --- |
| `--anthropic-upstream` | `MAGPIE_RUST_ANTHROPIC_UPSTREAM` | /v1/messages |
| `--openai-upstream` | `MAGPIE_RUST_OPENAI_UPSTREAM` | /v1/responses · /v1/responses/* · /v1/chat/completions · /v1/models |
| `--fallback` | `MAGPIE_RUST_FALLBACK_UPSTREAMS` | URL,URL |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | Clé indépendante réservée à Anthropic (CLI/env uniquement, jamais dans `magpie-rust.env`) |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | Clé indépendante réservée à OpenAI (CLI/env uniquement, jamais dans `magpie-rust.env`) |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | Autorise le basculement POST avec un `Idempotency-Key` non vide |

Un échec de connexion, une erreur 429 ou un quota explicitement épuisé (402/422) peut déclencher une bascule. Pour un POST avec erreur 5xx ou délai ambigu, utilisez --shared-idempotency avec une Idempotency-Key partagée ou activez --failover-on-5xx. Un renvoi peut entraîner des frais.

`GET /api/status` → `upstreams`, `current_upstream`, `failover_count`, `failovers` · [CLI / Desktop](docs/architecture.md)


- **Quotas** — Limite la taille du corps par requête et le cumul des octets et des requêtes par X-Magpie-Task-Id. La réponse HTTP 400 (413 si le corps d’un POST Messages, Chat Completions ou Responses est trop volumineux) indique dans error.message l’option à modifier et fournit reason, estimate et limit.
- **Blocage des doublons** — Au-delà du seuil dans la fenêtre prévue, les requêtes de méthode, chemin, paramètres, identifiants, tâche et corps identiques sont bloquées avant transmission (duplicate_request).
- **JSON / SSE** — L’ordre des octets JSON et SSE est préservé. Une fin tool_calls sans fragment d’appel d’outil ou une déconnexion du serveur interrompt le flux avec une erreur. Un flux commencé n’est jamais relancé.

> Les quotas portent sur le nombre de requêtes et les octets du corps. Octets de sortie et jetons déclarés servent aux statistiques. Les estimations ne chiffrent ni facture ni économies. La mémoire est vidée au redémarrage. Maximum de 4096 tâches et 4096 empreintes actives. Aucune authentification intégrée ni répartition de charge.



<a id="start"></a>

## Démarrage rapide

### 1. Installation

Linux x86_64 · macOS arm64 — Le script vérifie la dernière version avec .sha256 et l’installe dans ~/.local/bin.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
magpie-rust --version
```

Si nécessaire, ajoutez `~/.local/bin` avec la commande `export PATH=...` affichée. Pour fixer la version, utilisez `... | sh -s -- v0.14.22`

Windows x86_64 — Téléchargez le ZIP et le fichier .sha256 puis vérifiez avec Get-FileHash. [Déploiement](docs/deployment.md#install-a-github-release)

Compiler avec Rust stable et Cargo — `cargo install --locked --git https://github.com/wnzai/magpie-rust`

### 2. Configurer et démarrer

```sh
magpie-rust init --upstream https://api.anthropic.com   # or https://api.openai.com, or http://127.0.0.1:8080
magpie-rust serve
```

`magpie-rust init` écrit `~/.config/magpie-rust/magpie-rust.env`, le profil Codex et la configuration OpenCode dans le même dossier, puis indique la suite. Omettez `/v1` dans l’URL de base, les clients envoient déjà `/v1/...`. `magpie-rust serve` écrit une ligne JSON par requête sur stderr.

`http://127.0.0.1:8787` · `curl http://127.0.0.1:8787/healthz` — GET /healthz renvoie 200 ok si la passerelle fonctionne, sans vérifier le serveur cible ni les identifiants.

La passerelle peut fournir la liste des modèles configurés et remplacer le nom du groupe par le modèle sélectionné.



### 3. Connecter les clients

Utilisez uniquement des cibles de confiance. Chaque serveur sollicité reçoit le corps initial et Authorization ou x-api-key. Aucune télémétrie.

**Claude Code** (Anthropic Messages API, `x-api-key`)

```sh
export ANTHROPIC_BASE_URL=http://127.0.0.1:8787
export ANTHROPIC_API_KEY=sk-ant-...        # sent as x-api-key
claude
```

**Codex** (OpenAI Responses API, `Authorization: Bearer`)

Copiez le profil généré dans le dossier de configuration de Codex.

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

Vous pouvez aussi intégrer `provider.magpie-rust` au fichier `opencode.json` du projet.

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

Choisissez un modèle disponible sur la cible pour Codex et OpenCode avec `magpie-rust init --model <name>`. Un échange en flux avec appel d’outil a été vérifié pour chaque client sur un serveur simulé local.

2026-12-22 · Claude Code 2.1.332 · codex-cli 0.179.0 · opencode 1.19.6 · [`tests/clients.rs`](tests/clients.rs)

### Quotas par tâche

`X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` — L’ID et les identifiants isolent chaque tâche. Sans ID, la limite individuelle et le blocage des doublons restent actifs. Envoyez l’en-tête une seule fois.

| CLI | X-Magpie-Task-Id |
| --- | --- |
| Claude Code | `export ANTHROPIC_CUSTOM_HEADERS='X-Magpie-Task-Id: refactor-42'` |
| Codex | `[model_providers.magpie-rust]`: `http_headers = { "X-Magpie-Task-Id" = "refactor-42" }` |
| OpenCode | `provider.magpie-rust.options`: `"headers": { "X-Magpie-Task-Id": "refactor-42" }` |

### Docker

Compose publie uniquement sur la boucle locale de l’hôte (127.0.0.1:8787). Choisissez une cible accessible depuis le conteneur. Ajoutez une authentification et TLS avant toute exposition externe.

```sh
git clone https://github.com/wnzai/magpie-rust.git && cd magpie-rust
MAGPIE_RUST_UPSTREAM=https://api.anthropic.com docker compose up --build
curl --fail http://127.0.0.1:8787/healthz
```

[Déploiement](docs/deployment.md) · [Plateformes prises en charge](docs/support-matrix.md) · [Architecture](docs/architecture.md)

## Extensions, MCP et hôte local Bun optionnel

Magpie-Rust sépare nettement trois couches d’exécution, toutes activables à la demande :

- **Natif Rust / Tauri (par défaut, sans Bun ni Node) :** passerelle HTTP, garde native [`block-patterns`](docs/block-patterns.md), routeur stdio [`mcp serve`](docs/mcp.md) (registre vide au démarrage, politique par client `--allow`/`--limit`, `mcp doctor --probe` en lecture seule, blocage des dérives `mcp pin`), [`mcp hub`](docs/mcp-hub.md) loopback optionnel (jetons par client, libération `--idle`, `--share-stateless` explicite), découverte [`--on-demand`](docs/mcp-on-demand.md) (`find_tools` + rafraîchissement de `tools/list`), câblage sans conflit [`mcp-client`](docs/mcp-client.md) pour 6 clients et onglet **Extensions** dans Desktop ([`desktop-extensions.md`](docs/desktop-extensions.md)).
- **Hôte local Bun optionnel (`plugin host`, désactivé par défaut) :** utilise un binaire Bun installé séparément (privilèges utilisateur OS, pas de bac à sable ; aucun téléchargement automatique ni boutique en ligne). Impose `inspect` → `trust --sha256` (enregistré désactivé) → `enable` et permet de changer ou restaurer une version sans mettre à jour Magpie-Rust (`unpack`/`update`/`rollback --accept`). Couvre les plugins d’outils OpenCode vérifiés (`plugin host mcp`, `--reuse-idle-ms` sans état optionnel), les fournisseurs Chat/Responses/SSE avec clé API ou OAuth compatible (`plugin host serve`), les tests hors ligne `cases.json` (`check-middleware`) et le middleware au premier plan `POST /v1/chat/completions` (`serve --middleware`).
- **Pont loopback Magpie d’origine (`plugin discover`/`add`) :** utile uniquement pour les connexions non prises en charge, les comptes/mises à jour gérés, les hooks complets `moejs`/`magpie.hooks`, les pages GUI ou la synchronisation Library ([`plugin-bridge.md`](docs/plugin-bridge.md)).
- **Approbation et limites OpenWork :** `mcp-client` n’écrit jamais d’options d’auto-approbation (Claude `.mcp.json` reste `Pending approval`, Codex exige un projet approuvé, Gemini omet `trust` et `mcp-client deskdive-guide` préserve la confirmation locale HUD `Confirm` de DeskDive). OpenWork utilise `--project <WORKSPACE>` en format plat `mcp` sans modifier `runtime.sqlite`, refuse UTF-8 BOM et les formats mixtes ; déclenchez **Reload engine** dans OpenWork après modification.

[Routeur MCP](docs/mcp.md) · [Câblage clients & OpenWork](docs/mcp-client.md) · [MCP Hub loopback](docs/mcp-hub.md) · [Outils à la demande](docs/mcp-on-demand.md) · [Plugins & middleware Bun](docs/plugin-host.md) · [Hôte fournisseur Bun](docs/plugin-provider-host.md) · [Réutilisation des workers](docs/plugin-reuse-experiment.md) · [Pont Magpie d’origine](docs/plugin-bridge.md) · [UI Desktop Extensions](docs/desktop-extensions.md)

<a id="desktop"></a>

## Magpie-Rust Desktop

[`app/`](app/) — L’application Tauri 2 démarre et arrête le même binaire magpie-rust et écrit la configuration comme magpie-rust init. Copiez les commandes de connexion et ajustez les quotas et la fenêtre de détection. Le nouvel onglet **Extensions** ([`desktop-extensions.md`](docs/desktop-extensions.md)) s’ouvre hors ligne avant même la configuration d’un upstream, affiche la visibilité des backends MCP sur les 6 clients et l’état de confiance des plugins locaux (sans exposer de secrets, `argv` ni chemins sources), impose une confirmation en ligne avant activation/désactivation et n’exécute `mcp doctor --probe` qu’au clic (liste d’outils uniquement, aucun appel d’outil). Chaque seconde, le tableau de bord interroge GET /api/status pour afficher les quotas, la connectivité, la latence p50/p99 et les dernières requêtes. Les refus apparaissent en rouge avec leur motif. Le thème suit le système et le bandeau propose huit langues.

<table><tr>
<td width="78%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dashboard-dark.png" />
  <img src="docs/screenshots/app-dashboard-light.png" alt="Magpie-Rust Desktop v0.12.3, vraie interface rendue avec des données d’état simulées (aucun appel payant) : câblage réversible des clients, historique de bascule, quotas par tâche et requêtes bloquées en local." width="100%" />
</picture></td>
<td width="22%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.png" />
  <img src="docs/screenshots/phone-light.png" alt="Coupe-circuit mobile : suspendez les nouvelles requêtes depuis votre téléphone (mock.local)" width="100%" />
</picture></td>
</tr></table>

<sub>Magpie-Rust Desktop v0.12.3, vraie interface rendue avec des données d’état simulées (aucun appel payant) : câblage réversible des clients, historique de bascule, quotas par tâche et requêtes bloquées en local.</sub>

[Magpie-Rust Desktop v0.14.22](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · macOS arm64 (`.dmg`) · Windows x64 (`.msi`, `.exe`) · Linux x64 (`.AppImage`, `.deb`)

Voir la [vérification sur macOS](docs/deployment.md#macos-desktop-dmg). Les programmes d’installation Windows ne sont pas signés. SmartScreen peut afficher un avertissement.

### Compilation locale

```sh
cargo build --release --locked
mkdir -p app/src-tauri/binaries
cp target/release/magpie-rust "app/src-tauri/binaries/magpie-rust-$(rustc -vV | sed -n 's/host: //p')"
cd app && npm ci && npx tauri build
```

`npm test` (Vitest) · `npm run screenshots` — Ces commandes testent l’interface sans fenêtre, avec Chrome en mode sans interface et des données simulées pour les captures. Dans `app/src-tauri`, `cargo test` vérifie l’initialisation, le démarrage, l’état et l’arrêt du vrai binaire.

### `GET /api/status`

Le client et `Host` doivent être sur la boucle locale, sinon le serveur renvoie `403` contre le rebinding DNS. Aucune clé, aucun corps, paramètre de requête ou texte du modèle. Test TCP toutes les 10 s, latence des seules requêtes transmises et historique des 200 dernières.

- `version`, `uptime_s`, `config` (`listen`, `upstream`, Quotas)
- `upstream` → `reachable`, `target`, `connect_ms`, `error`
- `latency` → `samples`, `p50_ms`, `p99_ms`
- `tasks` → ID → `requests`, `input_bytes` (`used` / `limit` / `remaining`), `output_bytes`, `model_tokens`
- `recent_requests` → `method`, `path`, `status`, `duration_ms`, `blocked`, `reason`, `task`
- `providers`, `groups`, `profiles`, `active_profile`, `agent_routes`, `gate`, `usage_ledger` → pool de fournisseurs, groupes de basculement, profils, routes par agent, état du coupe-circuit et registre d’usage (jamais de clés API)

<a id="help"></a>

## Dépannage

Les clients interprètent 429 comme une limitation de débit et réessaient ou masquent le motif. Magpie-Rust répond donc par 400 en cas de refus. `x-should-retry: false` · HTTP 400 / 413 / 502

| stderr / HTTP | Cause et solution |
| --- | --- |
| `magpie-rust: no upstream configured. Run magpie-rust init --upstream <URL> ...` | Configuration absente. `magpie-rust init --upstream <URL>` · `MAGPIE_RUST_UPSTREAM` |
| `magpie-rust: 127.0.0.1:8787 is already in use, probably by another magpie-rust ...` | Port occupé. Arrêtez l’autre processus ou modifiez le port et l’URL du client. `--listen 127.0.0.1:<port>` |
| `drop the trailing /v1: clients already send /v1/... paths` | Retirez le suffixe `/v1`. `--upstream` |
| `upstream_unreachable` · stderr → `502 Magpie-Rust: could not connect to the upstream ...` | Démarrez le serveur ou corrigez son URL. Pour réessayer `--upstream` · `--retries 2 --max-attempts 3` |
| `413 Magpie-Rust: request body is N bytes, over the per-request limit of 33554432 ...` | Les autres routes renvoient 400. Résumez la conversation ou augmentez la limite (premier échange Claude Code ≈ 90 KB). `--max-request-bytes` ≤ 64 MiB |
| `400 Magpie-Rust: this task already used its 32 requests ...` / `... over its limit of ...` | Quota épuisé. Utilisez un nouvel ID ou augmentez les limites. `X-Magpie-Task-Id` · `--max-task-requests` / `--max-task-input-bytes` |
| `400 Magpie-Rust: identical request #4 inside the duplicate window ...` | Quatre envois identiques en 2 s. Vérifiez la boucle de tentatives, augmentez le seuil ou désactivez la détection. `--max-identical-requests` / `--duplicate-window-ms 0` |
| `400 Magpie-Rust: X-Magpie-Task-Id must be sent once, as 1-64 characters ...` | Corrigez la valeur et ne répétez pas l’en-tête. `X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` |

<a id="performance"></a>

## Performances

Mesurez le surcoût de transfert local natif sur votre propre matériel et compilation (hors temps du modèle, pont inter-protocoles, interface desktop et Companion) :

```sh
cargo build --release --locked
cargo run --release --locked --example overhead -- target/release/magpie-rust
```

Le banc [`examples/overhead.rs`](examples/overhead.rs) lance un serveur HTTP local simulé dans le même processus répondant immédiatement (corps JSON d’environ 4 KiB avec `x-api-key`, plus un flux SSE de style Anthropic de 20 deltas texte envoyés bloc par événement) et compare les requêtes directes au passage par Magpie-Rust : 200 requêtes de chauffe puis 2 000 en série avec les réglages par défaut pour la latence, et 32 connexions simultanées pendant 5 s avec `--duplicate-window-ms 0` pour le débit (le suivi par défaut limite à 4 096 corps distincts par fenêtre de 2 s et renvoie `duplicate_tracker_capacity`). Les résultats dépendent du matériel, du système et de la compilation.

**Mesures historiques publiées :** [Mesures locales v0.4.0](docs/releases/v0.4.0.md#local-measurements) · [Vérification locale v0.5.0](docs/releases/v0.5.0.md#local-verification) · [Vérification macOS arm64 v0.9.1 (4.6 MiB RSS au repos)](docs/releases/v0.9.1.md#local-verification-macos-arm64)

**Taille de la CLI** · Tailles des fichiers CLI macOS arm64 en octets et rapport arrondi. Comparez le binaire extrait à l’exécutable autonome de Magpie.

[yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) (116,520,098 B) ÷ [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) (7,045,040 B ≈ 6.7 MiB) ≈ 17× · [Taille de la CLI](docs/migration.md#cli-size-check)

## Paramètres

Priorité décroissante — CLI → `MAGPIE_RUST_*` → `$MAGPIE_RUST_CONFIG` (`~/.config/magpie-rust/magpie-rust.env`, `KEY=VALUE`) · `magpie-rust serve --help`

| Option | Variable d’environnement | Valeur par défaut |
| --- | --- | --- |
| `--listen` | `MAGPIE_RUST_LISTEN` | `127.0.0.1:8787` |
| `--upstream` | `MAGPIE_RUST_UPSTREAM` | obligatoire |
| `--upstream-proxy` | `MAGPIE_RUST_UPSTREAM_PROXY` | `off` (direct par défaut ; `env` utilise `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY` ou une URL `http://`/`https://`, sans SOCKS, loopback toujours direct, persisté par `up`) |
| `--max-request-bytes` | `MAGPIE_RUST_MAX_REQUEST_BYTES` | 33,554,432 (32 MiB) |
| `--max-task-requests` | `MAGPIE_RUST_MAX_TASK_REQUESTS` | 32 |
| `--max-task-input-bytes` | `MAGPIE_RUST_MAX_TASK_INPUT_BYTES` | 8,388,608 |
| `--duplicate-window-ms` | `MAGPIE_RUST_DUPLICATE_WINDOW_MS` | 2,000 (0 pour désactiver) |
| `--max-identical-requests` | `MAGPIE_RUST_MAX_IDENTICAL_REQUESTS` | 3 |
| `--max-attempts` | `MAGPIE_RUST_MAX_ATTEMPTS` | 1 |
| `--retries` | `MAGPIE_RUST_RETRIES` | 0 |

## Confidentialité et limites

- Les journaux JSON sur stderr (request, response_usage) excluent paramètres de requête, corps, invites, texte du modèle, identifiants d’accès et ID de tâche bruts.
Un échec de connexion, une erreur 429 ou un quota explicitement épuisé (402/422) peut déclencher une bascule. Pour un POST avec erreur 5xx ou délai ambigu, utilisez --shared-idempotency avec une Idempotency-Key partagée ou activez --failover-on-5xx. Un renvoi peut entraîner des frais.
- L’analyse de l’usage lit au plus 1 MiB de JSON non compressé. Chaque événement SSE est limité à 1 MiB. Un flux compressé entraîne unsupported_sse_encoding.
- HTTP → `x-magpie-estimate-bytes`, `x-magpie-limit-bytes` · `X-Magpie-Task-Id` → `x-magpie-task-requests`, `x-magpie-task-input-bytes`
- HTTP 400 → `request_bytes_exceeded`, `task_requests_exceeded`, `task_input_bytes_exceeded`, `duplicate_request`, `duplicate_tracker_capacity`
- HTTP 413 → `request_bytes_exceeded` pour les POST Messages, Chat Completions et Responses
- [简体中文](README.zh-CN.md)

## Tests

```sh
cargo test --offline --locked
```

Après installation des dépendances, les tests locaux rejouent de vraies requêtes clientes sans modèle ni accès Internet. [`tests/gateway.rs`](tests/gateway.rs) · [`tests/clients.rs`](tests/clients.rs)

## Site statique et régénération des ressources

[`site/`](site/index.html) · [`languages.js`](site/languages.js) · [GitHub Pages](.github/workflows/pages.yml) · [`assets/`](assets) · [`social-preview.png`](assets/social-preview.png)

Aucune police externe, aucun script tiers ni traceur.

[Image 2.5](assets) · [`brand/`](assets/brand) · `social-preview.png` · `demo-light.gif` · `demo-dark.gif`

- `python3 scripts/brand/hero.py`
- `python3 assets/brand/src/build.py` ([assets/brand](assets/brand/README.md))
- `python3 -I scripts/brand/demo.py target/release/magpie-rust assets/demo.svg`

## Foire aux questions (FAQ)

<details>
<summary><strong><code>magpie-rust connect</code> risque-t-il de casser ou d’écraser ma configuration Claude Code, Codex ou OpenCode ? Comment revenir en arrière ?</strong></summary>

Non. Avant toute modification, `magpie-rust connect` crée une sauvegarde sans perte `.magpie-rust.bak` ainsi qu’un marqueur `.magpie-rust.json` (fermez d’abord les clients). La commande `magpie-rust disconnect all` restaure les octets d’origine à l’identique ou supprime les fichiers nouvellement créés. Si vous avez modifié le fichier manuellement après la connexion, Magpie-Rust vous avertit au lieu d’écraser vos changements.

</details>

<details>
<summary><strong>Le pont OpenAI ↔ Anthropic ou la bascule 503 peuvent-ils mélanger ou exposer mes clés API ?</strong></summary>

Jamais. Les routes de même protocole transmettent votre en-tête `Authorization` ou `x-api-key` d’origine uniquement au serveur correspondant. Les ponts inter-protocoles (`/bridge/v1/*`) et la bascule `503` ne transmettent **jamais** les identifiants d’un fournisseur à un autre : ils exigent des clés indépendantes via `--anthropic-api-key` (`MAGPIE_RUST_ANTHROPIC_API_KEY`) ou `--openai-api-key` (`MAGPIE_RUST_OPENAI_API_KEY`) en ligne de commande ou variable d’environnement uniquement. Aucune clé n’est écrite dans `magpie-rust.env`, `/api/status` ni dans les journaux stderr.

</details>

<details>
<summary><strong>Le coupe-circuit mobile nécessite-t-il un serveur cloud ou un compte ?</strong></summary>

Non, il fonctionne exclusivement sur votre réseau local (LAN) en HTTPS (`companion.py` sur `:9443`), avec un certificat approuvé par votre téléphone et un QR code ou lien à usage unique (session `HttpOnly` de 24 h, aucune clé de fournisseur sur le téléphone). La passerelle reste liée à `127.0.0.1:8787`, et le compagnon est en lecture seule par défaut sauf si `--control-dir` est explicitement activé.

</details>

<details>
<summary><strong>Pourquoi garder un périmètre plus restreint que Magpie ?</strong></summary>

La passerelle peut fournir la liste des modèles configurés et remplacer le nom du groupe par le modèle sélectionné.

</details>

<details>
<summary><strong>Pourquoi les blocages locaux renvoient-ils HTTP 400 plutôt que 429 ?</strong></summary>

Claude Code, Codex et OpenCode interprètent `429` comme une limitation temporaire du fournisseur et réessaient en boucle ou masquent le motif. Renvoyer `400` avec `x-should-retry: false` arrête immédiatement la boucle et indique le paramètre exact à ajuster. Le nom du binaire (`magpie-rust`), le dossier `~/.config/magpie-rust/` et le suffixe `.magpie-rust.bak` sont unifiés avec migration automatique au premier lancement.

</details>

## Documentation

| Document | Contenu |
| --- | --- |
| [Notes de version (`v0.14.22`)](docs/releases/v0.14.22.md) | Routeur/Hub MCP natif, `--on-demand`/`pin`/`probe`, `mcp-client` + OpenWork, Desktop Extensions, hôte Bun optionnel, contrôles de registre et retour arrière |
| [Journal des changements (`CHANGELOG`)](CHANGELOG.md) | Historique complet version par version |
| [Guide de migration](docs/migration.md) | Modes d’exécution, comparaison (`v0.14.11` vs `yetone/magpie v0.1.7847`), tests locaux, retour arrière et taille de la CLI |
| [Routage MCP et Hub](docs/mcp.md) | Routeur stdio, politiques par client, `--probe`, `pin`, [Hub loopback](docs/mcp-hub.md) et [découverte à la demande](docs/mcp-on-demand.md) |
| [Câblage clients MCP et OpenWork](docs/mcp-client.md) | Câblage/retrait sans conflit `mcp-client` pour 6 clients (dont OpenWork) et extraits DeskDive en lecture seule |
| [Plugins et middleware Bun locaux](docs/plugin-host.md) | Hôte Bun d’outils optionnel, `unpack`/`update`/`rollback`, middleware Chat, [hôte fournisseur](docs/plugin-provider-host.md), [réutilisation de workers](docs/plugin-reuse-experiment.md) et [pont d’origine](docs/plugin-bridge.md) |
| [Panneau Desktop Extensions](docs/desktop-extensions.md) | Interface d’extensions hors ligne, confirmation en ligne, test de connexion au clic et contrat CLI |
| [Architecture](docs/architecture.md) | Flux des requêtes, garde-fous, limites des ponts et porte de pause |
| [Guide de déploiement](docs/deployment.md) | Binaires précompilés, Docker Compose, contrôles de santé et isolation |
| [Matrice de support](docs/support-matrix.md) | Plateformes vérifiées, versions de clients et couverture fonctionnelle |
| [Signature Android](mobile/android/SIGNING.md) | Signature APK hors ligne, empreinte de certificat épinglé et vérification des sommes de contrôle |
| [Politique de sécurité](SECURITY.md) | Modèle de menace, isolation des identifiants et signalement de vulnérabilités |
| [Guide de contribution](CONTRIBUTING.md) | Flux de développement, conventions et liste de contrôle PR |

## Contribution et communauté

Les contributions sont les bienvenues : nouveaux adaptateurs de câblage pour d’autres clients de codage IA, tests de cas limites pour la traduction inter-protocoles et SSE, ou amélioration de la documentation dans les 8 langues.

Avant d’ouvrir une pull request, lancez les vérifications locales :

```sh
cargo fmt --check && cargo test --locked
```

- Partagez votre configuration ou lancez un échange dans [GitHub Discussions](https://github.com/wnzai/magpie-rust/discussions).
- Signalez un bug ou proposez une fonctionnalité via [GitHub Issues](https://github.com/wnzai/magpie-rust/issues).
- [Signaler un problème](https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml) · [Proposer une fonction](https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml) · [PR ouvertes](https://github.com/wnzai/magpie-rust/pulls)
- Consultez [`CONTRIBUTING.md`](CONTRIBUTING.md) pour les consignes détaillées.

## Projets associés et remerciements

> Magpie-Rust est un projet indépendant en Rust, sans affiliation ni approbation de [yetone/magpie](https://github.com/yetone/magpie).

Autres projets open source de [@wnzai](https://github.com/wnzai) :

- **[UnRattle](https://github.com/wnzai/unrattle)** ([unrattle.online](https://unrattle.online/)) — Convertit Anthropic Rattle (`.rt`) en projets Rust Cargo idiomatiques en quelques millisecondes (WASM navigateur + CLI hors ligne).
- **[Curtain](https://github.com/wnzai/curtain)** — Visualisez et masquez ce que les agents de contrôle voient sur votre écran Mac.
- **[Parachute](https://github.com/wnzai/parachute)** — Masque automatiquement en local les textes et captures sensibles avant l’envoi à l’IA et détecte les injections cachées.
- **[PortaPlug](https://github.com/wnzai/portaplug)** — Convertit et exécute les plugins OpenAI/Codex dans Claude Code, Cursor et OpenCode.

Communauté · [LINUX DO](https://linux.do/)

[Autres outils ↗](https://github.com/wnzai) · [PixelPatch](https://github.com/wnzai/pixelpatch) · [Kerf3D](https://github.com/wnzai/kerf3d)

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

### **Ce projet vous est utile ? Offrez-lui une ⭐ Star sur GitHub !**

[![Star Magpie-Rust](https://img.shields.io/github/stars/wnzai/magpie-rust?style=for-the-badge&color=2563EB&labelColor=0B0B0E&label=Star%20Magpie-Rust)](https://github.com/wnzai/magpie-rust)

<sub>Licence MIT · Rust pur · Zéro télémétrie · Projet indépendant (non affilié à yetone/magpie) · <a href="https://github.com/wnzai">@wnzai</a></sub>

</div>

## Licence

[MIT](LICENSE)
