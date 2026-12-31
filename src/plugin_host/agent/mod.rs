//! Static adapters for reviewed Magpie agent packages.
//! Never interpret agent JavaScript or accept configuration paths from a package.
mod aemeath;
mod agy;
mod aider_yaml;
mod bub_yaml;
pub(crate) mod catalog_agents;
mod catalog_rows;
mod design_catalog;
mod desktop;
mod desktop_toml;
mod finch;
mod freefall_toml;
mod json_keys;
mod kilo;
mod lorca;
mod meowcode;
mod nanobot_uebox;
mod nowledge;
mod ordered;
mod pair;
mod pi_manifest;
mod profiles;
mod reeve;
mod uosai;
mod wave;
mod zycode;
use super::{source, state_path};
use crate::paths;
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{ErrorKind, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
enum Adapter {
    Aider,
    Deepzora,
    ReasonixDesktop,
    Freefall,
    Rhino,
    Type4me,
    OpenCodeReview,
    Bub,
    Eta,
    PiDesktop,
    DesignWindows,
    DesignMac,
    Lorca,
    Kilo,
    ChatCut,
    OpenFish,
    Pig,
    Pine,
    Finch,
    Aemeath,
    Reeve,
    Wave,
    Freehand,
    BestAgent,
    Meowcode,
    Agy,
    Cowork,
    Junie,
    Workbuddy,
    WorkbuddyAi,
    Nanobot,
    Uebox,
    Zycode,
    UosAi,
    Nowledge,
}
const ALL: [Adapter; 33] = [
    Adapter::Aider,
    Adapter::Deepzora,
    Adapter::ReasonixDesktop,
    Adapter::Freefall,
    Adapter::Rhino,
    Adapter::Type4me,
    Adapter::OpenCodeReview,
    Adapter::Bub,
    Adapter::Eta,
    Adapter::PiDesktop,
    Adapter::DesignWindows,
    Adapter::DesignMac,
    Adapter::Lorca,
    Adapter::Kilo,
    Adapter::ChatCut,
    Adapter::OpenFish,
    Adapter::Pig,
    Adapter::Pine,
    Adapter::Finch,
    Adapter::Aemeath,
    Adapter::Reeve,
    Adapter::Wave,
    Adapter::Freehand,
    Adapter::BestAgent,
    Adapter::Meowcode,
    Adapter::Agy,
    Adapter::Cowork,
    Adapter::Junie,
    Adapter::Nanobot,
    Adapter::Uebox,
    Adapter::Zycode,
    Adapter::UosAi,
    Adapter::Nowledge,
];
const RHINO_KEYS: [json_keys::Path; 3] = [&["model"], &["baseUrl"], &["apiKey"]];
const TYPE4ME_KEYS: [json_keys::Path; 3] = [&["model"], &["baseURL"], &["apiKey"]];
// The original returns custom_providers.magpie whole; magpie writes model beside it.
const OCR_KEYS: [json_keys::Path; 3] = [&["provider"], &["custom_providers", "magpie"], &["model"]];
// Eta picks its model and reads /v1/models itself; the original writes no model.
const ETA_KEYS: [json_keys::Path; 3] = [&["version"], &["baseUrl"], &["apiKey"]];
// The original sets every top-level key of its manifest plus "magpie", one by one.
const PI_KEYS: [json_keys::Path; 12] = [
    &["schemaVersion"],
    &["id"],
    &["name"],
    &["version"],
    &["description"],
    &["author"],
    &["homepage"],
    &["main"],
    &["contributes"],
    &["permissions"],
    &["engines"],
    &["magpie"],
];
/// The original's fixed public key name; the local gateway does not check it.
const PI_KEY: &str = crate::PI_DESKTOP_LOCAL;
/// The original's public key name for MiniMax Design; the local gateway does not check it.
const DESIGN_KEY: &str = crate::MINIMAX_DESIGN_LOCAL;
const DESIGN_REFRESH: &str = "The gateway's models or address changed. Quit MiniMax Design, run magpie-rust agent minimax-design preview, then connect with the current --listen address, and reopen MiniMax Design.";
const DESIGN_QUIT: &str = "Quit MiniMax Design first; it rewrites hub-config.json while it runs. Reopen it afterwards and pick a model from the Magpie provider.";
// The original writes custom."custom:magpie" whole; each member is managed so
// members Lorca or the user add to the provider stay.
const LORCA_KEYS: [json_keys::Path; 6] = [
    &["custom", lorca::PROVIDER, "name"],
    &["custom", lorca::PROVIDER, "api"],
    &["custom", lorca::PROVIDER, "base_url"],
    &["custom", lorca::PROVIDER, "api_key"],
    &["custom", lorca::PROVIDER, "models"],
    &["custom", lorca::PROVIDER, "created_at"],
];
/// The original's public key name for Lorca; the local gateway does not check it.
const LORCA_KEY: &str = crate::LORCA_LOCAL;
const LORCA_RESTART: &str = "Lorca reads credentials.json once, when its local service starts: fully quit and reopen Lorca, then pick a model under Magpie.";
const LORCA_REFRESH: &str = "The gateway's models or address changed. Run magpie-rust agent lorca preview, then connect with the current --listen address, then fully quit and reopen Lorca.";
// The original writes provider.magpie whole and the top-level model.
const KILO_KEYS: [json_keys::Path; 2] = [&["provider", "magpie"], &["model"]];
/// The original's public key name for Kilo; the local gateway does not check it.
const KILO_KEY: &str = crate::KILO_LOCAL;
const KILO_RESTART: &str =
    "Kilo reads its settings when it starts: restart it to use the new model.";
const KILO_REFRESH: &str = "The gateway's models or address changed. Run magpie-rust agent kilo preview, then connect with the same --model and the current --listen address, and restart Kilo.";
// The original writes the whole "magpie" mode, ai:model included.
const WAVE_KEYS: [json_keys::Path; 1] = [&[wave::MODE]];
/// The original's public key name for Wave; the local gateway does not check it.
const WAVE_KEY: &str = crate::WAVE_LOCAL;
const WAVE_RESTART: &str = "Wave reads waveai.json live; pick the Magpie mode in Wave AI's mode dropdown once, or run wsh setconfig waveai:defaultmode=magpie.";
const WAVE_REFRESH: &str = "The gateway's model details or address changed. Run magpie-rust agent wave preview, then connect with the same --model and the current --listen address.";
const PI_REFRESH: &str = "Run magpie-rust agent pi-desktop-app preview and connect with the current --listen address, then restart Pi-Desktop or reload Magpie Gateway under Extensions.";

struct Package {
    id: &'static str,
    version: &'static str,
    entry: &'static str,
    digest: &'static str,
}
impl Adapter {
    fn built_in_catalog(self) -> bool {
        matches!(self, Self::Workbuddy | Self::WorkbuddyAi)
    }
    fn state_id(self) -> &'static str {
        match self {
            Self::Workbuddy => "workbuddy",
            Self::WorkbuddyAi => "workbuddy-ai",
            _ => self.package().id,
        }
    }
    fn package(self) -> Package {
        match self {
            Self::Aider => Package {
                id: "aider",
                version: "0.1.1",
                entry: "./aider.agent.js",
                digest: "0aa0a4a494f34d02cf8039fa44555beb099ccf1cdaae4e3193510d5e6d21ca69",
            },
            Self::Deepzora => Package {
                id: "deepzora",
                version: "0.2.1",
                entry: "./deepzora.agent.js",
                digest: "3adf792606c6e89867e542047750c8a6570e50000625af6e4d75e28f425b08d6",
            },
            Self::ReasonixDesktop => Package {
                id: "reasonix-desktop",
                version: "0.1.1",
                entry: "./reasonix-desktop.agent.js",
                digest: "1b72318885e21f19c7c9daa15d9970dcc75c40ed238d543882b08c71a8218c11",
            },
            Self::Freefall => Package {
                id: "freefall",
                version: "0.1.0",
                entry: "./freefall.agent.js",
                digest: "c47e9cc94d4111f985ad98445305578747fd7bac23f2118084593d1c2df6fd90",
            },
            Self::Rhino => Package {
                id: "rhino9-ai",
                version: "0.3.2",
                entry: "./rhino9-ai.agent.js",
                digest: "98180f8c358805399ebfbda53a0e2fef7677a892ef3f74d07187cbf82df14084",
            },
            Self::Type4me => Package {
                id: "type4me",
                version: "0.1.0",
                entry: "./type4me.agent.js",
                digest: "19a019e46e85c22a3b42351d813795743c4a62e1c007485690da01219205cc8e",
            },
            Self::OpenCodeReview => Package {
                id: "opencodereview",
                version: "0.1.1",
                entry: "./opencodereview.agent.js",
                digest: "e90f03e03e6cdf95307a007a33941dc5f9dba266f35a153360affa186f58f478",
            },
            Self::Bub => Package {
                id: "bub",
                version: "0.1.0",
                entry: "./bub.agent.js",
                digest: "1be7f55fd729ecae92d8958fc9eefa3f5e8f87962ead499909e6a71868e7e476",
            },
            Self::Eta => Package {
                id: "eta",
                version: "0.1.0",
                entry: "./eta.agent.js",
                digest: "3197216413607e9fc2ff173542cef2539751e2473d9080b938f0ea3b7b51ee7a",
            },
            Self::Pig => Package {
                id: "pig",
                version: "0.1.2",
                entry: "./pig.agent.js",
                digest: "313b0e2e4151f3029a8cd56d47b04f4cab4a975cc7d965341bbcd5a00fdbbe51",
            },
            Self::Finch => Package {
                id: "finch",
                version: "0.1.3",
                entry: "./finch.agent.js",
                digest: "7c02ab739a4f80656e8278d24ccc0cc1be828e81563c85cc4f74cc420114730f",
            },
            Self::Aemeath => Package {
                id: "aemeath",
                version: "0.1.0",
                entry: "./aemeath.agent.js",
                digest: "8e84fb264ea01b8cb4f2f007b83c911c0f5406ba5e2f833224719303df32fd50",
            },
            Self::Reeve => Package {
                id: "reeve",
                version: "0.1.0",
                entry: "./reeve.agent.js",
                digest: "2ae1a1d3fbb09c05816362518f57d40ad5a13d3b3c64e9717a17765bca295444",
            },
            Self::Pine => Package {
                id: "pine",
                version: "0.1.0",
                entry: "./pine.agent.js",
                digest: "810a3d9badc2bfd353727660756e63826ab3d62ad66a56519f22d6886ac2517d",
            },
            Self::PiDesktop => Package {
                id: "pi-desktop-app",
                version: "0.2.0",
                entry: "./pi-desktop.agent.js",
                digest: "f43dbb8397a41599728dfdd19ed61c25f999ad0c03cca290bae21391d92d4679",
            },
            // Both editions use the agent id minimax-design.
            Self::DesignWindows => Package {
                id: "minimax-design",
                version: "0.1.0",
                entry: "./minimax-design.agent.js",
                digest: "2e27acb39a08d9f9bb1e9d8c3f3baad105f3c965b6509807a9fc665c0603675b",
            },
            Self::DesignMac => Package {
                id: "minimax-design",
                version: "0.1.0",
                entry: "./minimax-design.agent.js",
                digest: "56e24716387c35b434f3496655c0f46a98888c89d699dbf65c7ac89425fe0848",
            },
            Self::Lorca => Package {
                id: "lorca",
                version: "0.1.0",
                entry: "./lorca.agent.js",
                digest: "3a0d305ae77c63eb840a1b7e70e30a72b5a2341a5567c38077da4d390b5aa424",
            },
            Self::Kilo => Package {
                id: "kilo",
                version: "0.1.0",
                entry: "./kilo.agent.js",
                digest: "08060ea1697acfc4765f60891cedacfdf0d3905e03c9695c6597ee3deb769a74",
            },
            Self::ChatCut => Package {
                id: "chatcut",
                version: "0.1.0",
                entry: "./chatcut.agent.js",
                digest: "f1795c192a09dcc300b28d9c66bccb06e9a49660ed8caffb04531bcc1b6cb7a5",
            },
            Self::OpenFish => Package {
                id: "openfish",
                version: "0.1.0",
                entry: "./openfish.agent.js",
                digest: "d94a5933421592ed430e0016fd1c54a53b67064ff845d6102c2c4a75ca4172cf",
            },
            Self::Freehand => Package {
                id: "freehand",
                version: "0.1.3",
                entry: "./freehand.agent.js",
                digest: "e544f55604f7da3e5dc3b93c20b8572684c0f803b679b012ad8c850cc3ce1ea1",
            },
            Self::BestAgent => Package {
                id: "best-agent",
                version: "0.1.0",
                entry: "./best-agent.agent.js",
                digest: "1706926a7348e67bdbeb0904b74d58fe8c777fa4a0f82b830bca4a0e67deb1ee",
            },
            Self::Meowcode => Package {
                id: "meowcode",
                version: "0.1.0",
                entry: "./meowcode.agent.js",
                digest: "b2d187c415971773afec555a5976656495a7b732758b31ef46eb4b6a89ed1db5",
            },
            Self::Agy => Package {
                id: "agy",
                version: "0.2.1",
                entry: "./agy.agent.js",
                digest: "4cc4187c7d61034d0e23055fa64e8e7a07efc888fcbd7ea97870dcad26c05c6b",
            },
            Self::Cowork => Package {
                id: "cowork",
                version: "0.1.1",
                entry: "./cowork.agent.js",
                digest: "674e7a3a20e200ca0f2b6e9d1d1e32589a9423b37fd39f2f8baf997e857fd09e",
            },
            Self::Junie => Package {
                id: "junie",
                version: "0.1.0",
                entry: "./junie.agent.js",
                digest: "c2c4da417b1d26819bbe9f0280de9e0654f8e2ac457d7eb4f6baf1fee73d134d",
            },
            Self::Workbuddy | Self::WorkbuddyAi => {
                unreachable!("built-in catalog adapter has no package")
            }
            Self::Nanobot => Package {
                id: "nanobot",
                version: "0.1.2",
                entry: "./nanobot.agent.js",
                digest: "b8843cdee000061aa48dcee290c2d6a6e2f72c72aac46f47a93a508144749b47",
            },
            Self::Uebox => Package {
                id: "uebox",
                version: "0.1.3",
                entry: "./uebox.agent.js",
                digest: "694c06c16bec70752adb06e0d7e5b27fbc64027283a8366379f7cdaf96542fdd",
            },
            Self::Nowledge => Package {
                id: "nowledge-mem",
                version: "0.1.2",
                entry: "./nowledge-mem.agent.js",
                digest: "403de1e6505512e09bac75d10383d654057eea11e4a8f534732ede8e52e9f7a6",
            },
            Self::Zycode => Package {
                id: "zycode",
                version: "0.2.0",
                entry: "./zycode.agent.js",
                digest: "7b9b141c03f513e321b823f84360351619293e0ca4d156d2175fc90b2636daad",
            },
            Self::UosAi => Package {
                id: "uos-ai",
                version: "0.1.1",
                entry: "./uos-ai.agent.js",
                digest: "9f596e1d0c8b0fbbed60c3dd2a2e2c307cbf40793dd8089775364a99f67cb74a",
            },
            Self::Wave => Package {
                id: "wave",
                version: "0.1.1",
                entry: "./wave.agent.js",
                digest: "2ec74bf7806e382afedd0c84914c52f7fa221cddf4c5185514f3decf6fbeeb01",
            },
        }
    }
    /// The npm name of the reviewed package.
    fn npm(self) -> &'static str {
        match self {
            Self::PiDesktop => "@magpie-community/agent-pi-desktop",
            Self::DesignWindows => "@magpie-community/agent-minimax-design",
            Self::DesignMac => "@magpie-community/agent-minimax-design-mac",
            Self::Aider => "@magpie-community/agent-aider",
            Self::Deepzora => "@magpie-community/agent-deepzora",
            Self::ReasonixDesktop => "@magpie-community/agent-reasonix-desktop",
            Self::Freefall => "@magpie-community/agent-freefall",
            Self::Rhino => "@magpie-community/agent-rhino9-ai",
            Self::Type4me => "@magpie-community/agent-type4me",
            Self::OpenCodeReview => "@magpie-community/agent-opencodereview",
            Self::Bub => "@magpie-community/agent-bub",
            Self::Eta => "@magpie-community/agent-eta",
            Self::Lorca => "@magpie-community/agent-lorca",
            Self::Kilo => "@magpie-community/agent-kilo",
            Self::ChatCut => "@magpie-community/agent-chatcut",
            Self::OpenFish => "@magpie-community/agent-openfish",
            Self::Pig => "@magpie-community/agent-pig",
            Self::Pine => "@magpie-community/agent-pine",
            Self::Finch => "@magpie-community/agent-finch",
            Self::Aemeath => "@magpie-community/agent-aemeath",
            Self::Reeve => "@magpie-community/agent-reeve",
            Self::Wave => "@magpie-community/agent-wave",
            Self::Freehand => "@magpie-community/agent-freehand",
            Self::BestAgent => "@magpie-community/agent-best-agent",
            Self::Meowcode => "@magpie-community/agent-meowcode",
            Self::Agy => "@magpie-community/agent-agy",
            Self::Cowork => "@magpie-community/agent-cowork",
            Self::Junie => "@magpie-community/agent-junie",
            Self::Workbuddy | Self::WorkbuddyAi => {
                unreachable!("built-in catalog adapter has no npm package")
            }
            Self::Nanobot => "@magpie-community/agent-nanobot",
            Self::Uebox => "@magpie-community/agent-uebox",
            Self::Nowledge => "@magpie-community/agent-nowledge-mem",
            Self::Zycode => "@magpie-community/agent-zycode",
            Self::UosAi => "@magpie-community/agent-uos-ai",
        }
    }
    fn design(self) -> Option<design_catalog::Mode> {
        match self {
            Self::DesignWindows => Some(design_catalog::Mode::Windows),
            Self::DesignMac => Some(design_catalog::Mode::Mac),
            _ => None,
        }
    }
    /// The MiniMax Design edition for this computer, if it has one.
    fn design_here() -> Option<Self> {
        if cfg!(windows) {
            Some(Self::DesignWindows)
        } else if cfg!(target_os = "macos") {
            Some(Self::DesignMac)
        } else {
            None
        }
    }
    /// Agents that pick their model in their own picker, so connect takes none.
    fn connect_only(self) -> bool {
        matches!(
            self,
            Self::Eta
                | Self::PiDesktop
                | Self::DesignWindows
                | Self::DesignMac
                | Self::Lorca
                | Self::Uebox
                | Self::UosAi
                | Self::Workbuddy
                | Self::WorkbuddyAi
        )
    }
    /// Agents whose file lists the gateway's models, so connect can refresh it.
    fn reads_catalog(self) -> bool {
        matches!(
            self,
            Self::Deepzora
                | Self::ReasonixDesktop
                | Self::PiDesktop
                | Self::DesignWindows
                | Self::DesignMac
                | Self::Lorca
                | Self::Kilo
                | Self::Freehand
                | Self::BestAgent
                | Self::Cowork
                | Self::Junie
                | Self::Workbuddy
                | Self::WorkbuddyAi
                | Self::Nanobot
                | Self::Uebox
                | Self::UosAi
                | Self::ChatCut
                | Self::OpenFish
                | Self::Pig
                | Self::Pine
                | Self::Finch
                | Self::Aemeath
                | Self::Reeve
                | Self::Wave
                | Self::Meowcode
                | Self::Agy
                | Self::Zycode
        )
    }
    /// Agents whose binding a later connect may replace in place.
    fn refreshable(self) -> bool {
        self.reads_catalog()
    }
    fn catalog(self, reg: &crate::registry::Registry) -> Result<Value, &'static str> {
        let mut catalog = crate::model_catalog(reg, Some(self.state_id()), false, None);
        if matches!(self, Self::Reeve) {
            reeve::prices(reg, catalog["data"].as_array_mut().ok_or(IO)?);
        }
        Ok(catalog)
    }

    fn keys(self) -> &'static [json_keys::Path] {
        match self {
            Self::Rhino => &RHINO_KEYS,
            Self::Type4me => &TYPE4ME_KEYS,
            Self::OpenCodeReview => &OCR_KEYS,
            Self::Eta => &ETA_KEYS,
            Self::PiDesktop => &PI_KEYS,
            Self::Lorca => &LORCA_KEYS,
            Self::Kilo => &KILO_KEYS,
            Self::Pig | Self::Pine => pair::MODELS,
            Self::Finch => finch::KEYS,
            Self::Aemeath => aemeath::KEYS,
            Self::Wave => &WAVE_KEYS,
            Self::Meowcode => meowcode::KEYS,
            Self::Agy => agy::KEYS,
            // MiniMax Design's keys depend on the model count; see design_keys.
            Self::Nowledge
            | Self::Zycode
            | Self::Freehand
            | Self::BestAgent
            | Self::Cowork
            | Self::Junie
            | Self::Workbuddy
            | Self::WorkbuddyAi
            | Self::Nanobot
            | Self::Uebox
            | Self::ChatCut
            | Self::OpenFish
            | Self::Reeve
            | Self::Aider
            | Self::Deepzora
            | Self::ReasonixDesktop
            | Self::Freefall
            | Self::Bub
            | Self::DesignWindows
            | Self::DesignMac
            | Self::UosAi => &[],
        }
    }
    fn config(self, home: &Path) -> Result<PathBuf, String> {
        self.config_in(home, std::env::var_os("APPDATA"))
    }

    fn config_in(
        self,
        home: &Path,
        roaming: Option<std::ffi::OsString>,
    ) -> Result<PathBuf, String> {
        let appdata: Vec<String>;
        let owned: Vec<&str>;
        let (dirs, file): (&[&str], &str) = match self {
            // Electron's userData for the app package @hilo/desktop.
            Self::DesignMac => (
                &["Library", "Application Support", "@hilo", "desktop"],
                "hub-config.json",
            ),
            Self::DesignWindows => {
                appdata = design_appdata(home, roaming)?;
                owned = appdata.iter().map(String::as_str).collect();
                (&owned, "hub-config.json")
            }
            Self::Aider => (&[], ".aider.conf.yml"),
            Self::Deepzora => (&[".deepzora"], "config.toml"),
            Self::ReasonixDesktop => (&[".reasonix"], "config.toml"),
            Self::Freefall => (&[".config", "freefall"], "config.toml"),
            Self::Rhino => (&[".config", "rhino9-magpie"], "settings.json"),
            Self::Type4me => (
                &["Library", "Application Support", "Type4Me"],
                "magpie-agent.json",
            ),
            Self::OpenCodeReview => (&[".opencodereview"], "config.json"),
            // The reviewed package names ~/.bub/config.yml; BUB_HOME is refused in run.
            Self::Bub => (&[".bub"], "config.yml"),
            // Eta prefers this path to $XDG_CONFIG_HOME/eta/magpie.json on every platform.
            Self::Eta => (&[".config", "eta"], "magpie.json"),
            // The original's config, ~/.lorca/credentials.json.
            Self::Lorca => (&[".lorca"], "credentials.json"),
            // The originals' files: Kilo's global config and Wave's AI modes.
            Self::Kilo => (&[".config", "kilo"], "kilo.jsonc"),
            Self::ChatCut => (&[".config", "chatcut"], "magpie.json"),
            Self::OpenFish => (&[".openfish"], "config.json"),
            Self::Pig => return pair::pig_path(home),
            Self::Pine => (&[".pine"], "models.json"),
            Self::Finch => (&[".finch", "config", "integrations"], "magpie.json"),
            Self::Aemeath => (&[".agents"], "aemeath.json"),
            Self::Reeve => (&[".config", "reeve"], "models.json"),
            Self::Wave => (&[".config", "waveterm"], "waveai.json"),
            Self::Freehand => (&[".freehand"], "config.json"),
            Self::BestAgent => (&[".best-agent"], "provider.json"),
            Self::Meowcode => {
                appdata = meowcode_appdata(home, roaming)?;
                owned = appdata.iter().map(String::as_str).collect();
                (&owned, "magpie.json")
            }
            Self::Agy => (&[".gemini", "antigravity-cli"], "magpie-settings.json"),
            Self::Cowork => (&[".codely"], "ide-settings.json"),
            Self::Junie => (&[".junie", "magpie"], "connection.json"),
            Self::Workbuddy => {
                if let Some(raw) = std::env::var_os("WORKBUDDY_CONFIG_DIR") {
                    let p = PathBuf::from(raw);
                    if !p.is_absolute()
                        || !p.starts_with(home)
                        || p.components()
                            .any(|c| matches!(c, std::path::Component::ParentDir))
                    {
                        return Err("Expected WORKBUDDY_CONFIG_DIR within the selected home".into());
                    }
                    return Ok(p.join("models.json"));
                }
                (&[".workbuddy"], "models.json")
            }
            Self::WorkbuddyAi => (&[".workbuddy-ai"], "models.json"),
            Self::Nanobot => (&[".nanobot"], "config.json"),
            Self::Uebox => {
                let override_dir = std::env::var_os("UEBOX_USER_DATA").filter(|x| !x.is_empty());
                appdata = if let Some(dir) = override_dir {
                    roaming_parts(home, Some(dir), [])?
                } else if cfg!(windows) {
                    roaming_parts(home, roaming, ["unreal-box"])?
                } else if cfg!(target_os = "macos") {
                    vec![
                        "Library".into(),
                        "Application Support".into(),
                        "unreal-box".into(),
                    ]
                } else {
                    let base = std::env::var_os("XDG_CONFIG_HOME")
                        .filter(|x| !x.is_empty())
                        .unwrap_or_else(|| home.join(".config").into_os_string());
                    roaming_parts(home, Some(base), ["unreal-box"])?
                };
                if appdata.is_empty() {
                    return Err(IO.into());
                }
                owned = appdata.iter().map(String::as_str).collect();
                (&owned, "models.json")
            }
            // The folder Pi-Desktop loads as a local plugin.
            Self::PiDesktop => (&[".config", "magpie-pi-desktop", "plugin"], "manifest.json"),
            Self::Zycode => return Err(IO.into()),
            Self::UosAi => return Err(IO.into()),
            Self::Nowledge => return Err(IO.into()),
        };
        // Refuse a linked or special parent so a write cannot leave the home.
        let mut parent = home.to_owned();
        for dir in dirs {
            parent.push(dir);
            match parent.symlink_metadata() {
                Ok(m) if m.is_dir() => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                _ => return Err(IO.into()),
            }
        }
        Ok(parent.join(file))
    }
    // The shared editor preserves JSONC. Check the actual target's reader
    // separately, so a successful write is not mistaken for a usable config.
    fn check_format(self, text: &str) -> Result<(), &'static str> {
        match self {
            Self::Finch | Self::Aemeath
                if !text.is_empty()
                    && (lorca::has_duplicate_keys(text)
                        || !serde_json::from_str::<Value>(text).is_ok_and(|v| v.is_object())) =>
            {
                Err("Expected a plain JSON object with unique keys")
            }
            Self::DesignWindows | Self::DesignMac
                if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() =>
            {
                Err("MiniMax Design requires plain JSON in hub-config.json")
            }
            Self::Lorca if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() => {
                Err("Lorca requires plain JSON in credentials.json")
            }
            Self::Agy | Self::Meowcode if lorca::has_duplicate_keys(text) => {
                Err("Duplicate overlay keys")
            }
            Self::Lorca if lorca::has_duplicate_keys(text) => {
                Err("Lorca requires credentials.json without repeated keys")
            }
            Self::Lorca
                if serde_json::from_str::<Value>(text).is_ok_and(|v| {
                    !v.is_object() || v.get("custom").is_some_and(|c| !c.is_object())
                }) =>
            {
                Err("credentials.json has an unexpected layout for Lorca's custom providers")
            }
            Self::PiDesktop if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() => {
                Err("Pi-Desktop requires plain JSON in manifest.json")
            }
            Self::OpenCodeReview
                if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() =>
            {
                Err(
                    "Open Code Review requires JSON without comments, trailing commas or a byte order mark",
                )
            }
            Self::Type4me if crate::mcp_client::jsonc::has_comments(text) => {
                Err("Type4Me does not accept comments in magpie-agent.json")
            }
            // Wave reads its config with Go's encoding/json.
            Self::Freehand
            | Self::BestAgent
            | Self::Meowcode
            | Self::Agy
            | Self::ChatCut
            | Self::OpenFish
            | Self::Cowork
            | Self::Junie
            | Self::Nanobot
            | Self::Uebox
                if serde_json::from_str::<Value>(text).is_err() =>
            {
                Err("Expected plain JSON")
            }
            Self::Wave if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() => {
                Err("Wave requires plain JSON in waveai.json")
            }
            Self::Wave
                if serde_json::from_str::<Value>(text)
                    .is_ok_and(|v| v.get(wave::MODE).is_some_and(|m| !m.is_object())) =>
            {
                Err("waveai.json has an unexpected magpie value")
            }
            Self::Eta if text.len() > 64 * 1024 => {
                Err("Eta requires magpie.json to fit within 64 KiB")
            }
            Self::Eta if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() => {
                Err("Eta requires plain JSON in magpie.json")
            }
            _ => Ok(()),
        }
    }

    /// Lorca's edit with an explicit created_at; None means the first connect, now.
    fn lorca_edit(
        self,
        input: &str,
        addr: SocketAddr,
        rows: &[Value],
        created: Option<u64>,
    ) -> Result<(String, Value), String> {
        let base = format!("http://{addr}/agent/lorca/v1");
        if !input.trim().is_empty() {
            self.check_format(input)?;
        }
        // created_at is the moment of the first connect; a refresh keeps it.
        let created = created.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        });
        let values = lorca::provider(&base, LORCA_KEY, rows, created);
        let updated = json_keys::edit(input, self.keys(), &values)?;
        self.check_format(&updated)?;
        let models = values[4].as_array().map_or(0, Vec::len);
        let report = json!({
            "config": "~/.lorca/credentials.json",
            "provider": format!("custom.{}", lorca::PROVIDER),
            "baseUrl": base,
            "apiKey": LORCA_KEY,
            "models": models,
            "restart": LORCA_RESTART,
        });
        Ok((updated, report))
    }

    fn edit(
        self,
        input: &str,
        addr: SocketAddr,
        model: &str,
        rows: &[Value],
    ) -> Result<(String, Value), String> {
        match self {
            Self::Nanobot | Self::Uebox => nanobot_uebox::edit(self, input, addr, model, rows),
            Self::UosAi => unreachable!(),
            Self::Meowcode => meowcode::edit(input, addr, model, rows),
            Self::Agy => Err("AGY requires the base settings".into()),
            Self::Cowork
            | Self::Junie
            | Self::Workbuddy
            | Self::WorkbuddyAi
            | Self::Nowledge
            | Self::Zycode => {
                unreachable!("catalog adapters use multi-file path")
            }
            Self::ChatCut | Self::OpenFish => desktop::edit(self, input, addr, model, rows),
            Self::Freehand | Self::BestAgent => profiles::edit(self, input, addr, model, rows),
            Self::Finch | Self::Aemeath => {
                self.check_format(input)?;
                let result = if matches!(self, Self::Finch) {
                    finch::edit(input, addr, model, rows)?
                } else {
                    aemeath::edit(input, addr, model, rows)?
                };
                self.check_format(&result.0)?;
                Ok(result)
            }
            Self::Reeve => reeve::edit(input, addr, model, rows),
            Self::Lorca => self.lorca_edit(input, addr, rows, lorca::created_at(input)),
            Self::DesignWindows | Self::DesignMac => {
                let mode = self.design().ok_or(IO)?;
                let base = format!("http://{addr}/agent/minimax-design/v1");
                let entries = design_catalog::connect(mode, &base, DESIGN_KEY, rows)?;
                if !input.trim().is_empty() {
                    self.check_format(input)?;
                }
                let paths: Vec<[&str; 3]> = entries
                    .iter()
                    .map(|(k, _)| design_path(k))
                    .collect::<Result<_, _>>()?;
                let refs: Vec<&[&str]> = paths.iter().map(|p| &p[..]).collect();
                let values: Vec<Value> = entries.iter().map(|(_, v)| v.clone()).collect();
                let updated = json_keys::edit(input, &refs, &values)?;
                self.check_format(&updated)?;
                // Check the written entries read back exactly as the original's.
                if design_entries(&updated)? != entries {
                    return Err("MiniMax Design settings did not read back as written".into());
                }
                let report = json!({
                    "config": match mode {
                        design_catalog::Mode::Mac => "~/Library/Application Support/@hilo/desktop/hub-config.json",
                        design_catalog::Mode::Windows => "%APPDATA%\\@hilo\\desktop\\hub-config.json",
                    },
                    "edition": self.npm(),
                    "baseUrl": base,
                    "apiKey": DESIGN_KEY,
                    "skipped_models": rows.len().saturating_sub(entries.iter().filter_map(|(_,v)| v["models"].as_array()).map(Vec::len).sum::<usize>()),
                    "entries": entries.iter().map(|(k, v)| json!({"key": k, "models": v["models"].as_array().map_or(0, Vec::len)})).collect::<Vec<_>>(),
                    "restart": DESIGN_QUIT,
                });
                Ok((updated, report))
            }
            Self::PiDesktop => {
                let base = format!("http://{addr}/agent/pi-desktop-app/v1");
                let doc = pi_manifest::manifest(&base, PI_KEY, rows)?;
                if !input.trim().is_empty() {
                    self.check_format(input)?;
                }
                let values: Vec<Value> = PI_KEYS.iter().map(|k| doc[k[0]].clone()).collect();
                let updated = json_keys::edit(input, self.keys(), &values)?;
                self.check_format(&updated)?;
                let cards = doc["contributes"]["providers"]
                    .as_array()
                    .map_or(&[][..], Vec::as_slice);
                let report = json!({
                    "plugin_folder": "~/.config/magpie-pi-desktop/plugin",
                    "baseUrl": base,
                    "apiKey": PI_KEY,
                    "providers": cards.iter().map(|p| json!({"id":p["id"],"name":p["name"],"models":p["models"].as_array().map_or(0, Vec::len)})).collect::<Vec<_>>(),
                    "restart": "In Pi-Desktop, once: Extensions > More actions > Load local plugin, choose .config/magpie-pi-desktop/plugin in your user folder, then Settings > AI providers > Add provider > Magpie (and each Magpie N card) with the key magpie-pi-desktop-app. Pi-Desktop reads the model list when it starts, so restart it after each connect.",
                    "refresh": PI_REFRESH,
                });
                Ok((updated, report))
            }
            Self::Kilo => {
                let base = format!("http://{addr}/agent/kilo/v1");
                if catalog_rows::find(rows, model).is_none() {
                    return Err("the model is not in the gateway's model list for Kilo; check magpie-rust models".into());
                }
                let provider = kilo::provider(&base, KILO_KEY, rows);
                let picked = format!("magpie/{model}");
                if !input.trim().is_empty() {
                    self.check_format(input)?;
                }
                let updated =
                    json_keys::edit(input, self.keys(), &[provider.value(), json!(picked)])?;
                let updated = ordered::splice(&updated, KILO_KEYS[0], &provider)?;
                self.check_format(&updated)?;
                let report = json!({
                    "config": "~/.config/kilo/kilo.jsonc",
                    "provider": "provider.magpie",
                    "model": picked,
                    "baseURL": base,
                    "apiKey": KILO_KEY,
                    "models": kilo::count(&provider),
                    "restart": KILO_RESTART,
                });
                Ok((updated, report))
            }
            Self::Pig | Self::Pine => Err(IO.into()),
            Self::Wave => {
                let base = format!("http://{addr}/agent/wave/v1");
                let row = catalog_rows::find(rows, model).ok_or(
                    "the model is not in the gateway's model list for Wave; check magpie-rust models",
                )?;
                let mode = wave::mode(&base, WAVE_KEY, row);
                if !input.trim().is_empty() {
                    self.check_format(input)?;
                }
                let updated = json_keys::edit(input, self.keys(), &[mode.value()])?;
                let updated = ordered::splice(&updated, WAVE_KEYS[0], &mode)?;
                self.check_format(&updated)?;
                let v = mode.value();
                let report = json!({
                    "config": "~/.config/waveterm/waveai.json",
                    "mode": wave::MODE,
                    "display:name": v["display:name"],
                    "ai:model": model,
                    "ai:endpoint": v["ai:endpoint"],
                    "ai:apitoken": WAVE_KEY,
                    "ai:capabilities": v["ai:capabilities"],
                    "restart": WAVE_RESTART,
                });
                Ok((updated, report))
            }
            Self::Aider => {
                let base = format!("http://{addr}/v1");
                let model = format!("openai/{model}");
                let output = aider_yaml::edit(input, &model, &base, KEY)?;
                Ok((
                    output,
                    json!({"model":model,"openai-api-base":base,"openai-api-key":"[redacted]","show-model-warnings":false,"restart":"Restart Aider after connecting"}),
                ))
            }
            Self::Deepzora | Self::ReasonixDesktop => {
                desktop_toml::edit(self, input, addr, model, rows)
            }
            Self::Freefall => {
                let base = format!("http://{addr}/agent/freefall/v1");
                let provider = format!("openai-compatible:{model}");
                let output = freefall_toml::edit(input, &provider, &base)?;
                Ok((
                    output,
                    json!({"provider":provider,"base_urls.openai-compatible":base,
                    "notice":"All openai-compatible models share this URL. Screen frames and task text can reach the upstream provider. Check existing API key environment variables before starting.",
                    "restart":"Restart freefall serve without --provider, FREEFALL_PROVIDER or FREEFALL_OPENAI_COMPATIBLE_BASE_URL. Start in Dry-run."}),
                ))
            }
            Self::Bub => {
                // type openai works with Bub 0.5.1 and 0.6.3; the path names the agent.
                let base = format!("http://{addr}/agent/bub/v1");
                let model = format!("magpie:{model}");
                let output = bub_yaml::edit(input, &model, &base, KEY)?;
                Ok((
                    output,
                    json!({"model":model,"providers.magpie":{"type":"openai","api_base":base,"api_key":"[redacted]"},
                    "notice":"Needs Bub 0.5.1 or later. Bub 0.6 sends Responses API requests for type openai.",
                    "restart":"Restart bub gateway and open a new bub chat session"}),
                ))
            }
            Self::Rhino | Self::Type4me | Self::OpenCodeReview | Self::Eta => {
                let root = format!("http://{addr}");
                let v1 = format!("{root}/v1");
                let (values, report) = match self {
                    Self::Rhino => (
                        vec![json!(model), json!(root), json!(KEY)],
                        json!({"model":model,"baseUrl":root,"apiKey":"[redacted]",
                        "restart":"Install the companion Magpie-Rhino plug-in yourself. The panel reads the file at each new turn."}),
                    ),
                    Self::Type4me => (
                        vec![json!(model), json!(v1), json!(KEY)],
                        json!({"model":model,"baseURL":v1,"apiKey":"[redacted]",
                        "restart":"Choose Magpie (Local Gateway) in Type4Me. It reads the file before each dictation."}),
                    ),
                    // The original's contract: a bare loopback origin, no /v1.
                    Self::Eta => (
                        vec![json!(1), json!(root), json!(crate::ETA_LOCAL)],
                        json!({"version":1,"baseUrl":root,"apiKey":"[redacted]",
                        "restart":"Fully quit and reopen Eta, then pick a model from its Magpie group."}),
                    ),
                    _ => (
                        vec![
                            json!("magpie"),
                            json!({"url":root,"protocol":"anthropic","api_key":KEY}),
                            json!(model),
                        ],
                        json!({"provider":"magpie","model":model,
                        "custom_providers.magpie":{"url":root,"protocol":"anthropic","api_key":"[redacted]"},
                        "restart":"The next ocr review or ocr scan reads the file."}),
                    ),
                };
                if !input.trim().is_empty() {
                    self.check_format(input)?;
                }
                let updated = json_keys::edit(input, self.keys(), &values)?;
                self.check_format(&updated)?;
                Ok((updated, report))
            }
        }
    }
    fn restore(self, original: &str, applied: &str, current: &str) -> Result<String, &'static str> {
        if matches!(
            self,
            Self::Agy | Self::Meowcode | Self::Finch | Self::Aemeath
        ) {
            self.check_format(current)?;
        }
        match self {
            Self::Nanobot | Self::Uebox => nanobot_uebox::restore(self, original, applied, current),
            Self::UosAi => Err(IO),
            Self::ChatCut | Self::OpenFish => desktop::restore(self, original, applied, current),
            Self::Freehand | Self::BestAgent => profiles::restore(self, original, applied, current),
            Self::Aider => aider_yaml::restore(original, applied, current),
            Self::Deepzora | Self::ReasonixDesktop => {
                desktop_toml::restore(original, applied, current)
            }
            Self::Freefall => freefall_toml::restore(original, applied, current),
            Self::Bub => bub_yaml::restore(original, applied, current),
            Self::DesignWindows | Self::DesignMac => {
                let names = design_keys(original, applied)?;
                let paths: Vec<[&str; 3]> = names
                    .iter()
                    .map(|k| design_path(k))
                    .collect::<Result<_, _>>()?;
                let refs: Vec<&[&str]> = paths.iter().map(|p| &p[..]).collect();
                json_keys::restore(original, applied, current, &refs)
            }
            Self::Reeve => reeve::restore(original, applied, current),
            Self::Lorca => {
                self.check_format(current)?;
                json_keys::restore(
                    original,
                    applied,
                    &lorca::align(applied, current),
                    self.keys(),
                )
            }
            // Clients may reformat the file without changing managed values.
            Self::Meowcode | Self::Agy | Self::Finch | Self::Aemeath | Self::Kilo | Self::Wave => {
                json_keys::restore(
                    original,
                    applied,
                    &ordered::align(applied, current, self.keys()),
                    self.keys(),
                )
            }
            _ => json_keys::restore(original, applied, current, self.keys()),
        }
    }
}
const IO: &str = "cannot safely access the agent configuration or recovery record";
const LIMIT: u64 = 512 * 1024;
const KEY: &str = "magpie-rust-local";

#[derive(Subcommand)]
pub(crate) enum Agent {
    /// Prepare Kimi Work tools or resolve completed Agent calls from JSON on stdin.
    #[command(subcommand)]
    KimiWork(crate::kimi_desktop::agent::Action),
    /// Use the static adapter for @magpie-community/agent-aider 0.1.1.
    #[command(subcommand)]
    Aider(Action),
    /// Configure Deepzora 0.2.1 via its native config.toml.
    #[command(subcommand)]
    Deepzora(Action),
    /// Configure Reasonix Desktop 0.1.1 via its native config.toml.
    #[command(subcommand)]
    ReasonixDesktop(Action),
    /// Use the static adapter for @magpie-community/agent-freefall 0.1.0.
    #[command(subcommand)]
    Freefall(Action),
    /// Use the static adapter for @magpie-community/agent-rhino9-ai 0.3.2.
    #[command(name = "rhino9-ai", subcommand)]
    Rhino(Action),
    /// Use the static adapter for @magpie-community/agent-type4me 0.1.0.
    #[command(subcommand)]
    Type4me(Action),
    /// Use the static adapter for @magpie-community/agent-opencodereview 0.1.1.
    #[command(subcommand)]
    Opencodereview(Action),
    /// Use the static adapter for @magpie-community/agent-bub 0.1.0.
    #[command(subcommand)]
    Bub(Action),
    /// Use the static adapter for @magpie-community/agent-eta 0.1.0 (no --model).
    #[command(subcommand)]
    Eta(Action),
    /// Use the static adapter for @magpie-community/agent-lorca 0.1.0 (no --model).
    #[command(subcommand)]
    Lorca(Action),
    /// Use the static adapter for @magpie-community/agent-kilo 0.1.0 (Kilo Code).
    #[command(subcommand)]
    Kilo(Action),
    /// Use the static adapter for @magpie-community/agent-wave 0.1.1 (Wave Terminal).
    #[command(subcommand)]
    Wave(Action),
    /// Use the static adapter for FreeHand.
    #[command(subcommand)]
    Freehand(Action),
    /// Use the static adapter for Best Agent.
    #[command(name = "best-agent", subcommand)]
    Best(Action),
    #[command(name = "meowcode", subcommand)]
    Meowcode(Action),
    #[command(subcommand)]
    Agy(AgyAction),
    /// Use the static adapter for Tuanjie Cowork.
    #[command(subcommand)]
    Cowork(Action),
    /// Use the static adapter for Junie CLI.
    #[command(subcommand)]
    Junie(Action),
    /// Configure WorkBuddy's local model picker.
    #[command(name = "workbuddy", subcommand)]
    Workbuddy(Action),
    /// Configure WorkBuddy AI's local model picker.
    #[command(name = "workbuddy-ai", subcommand)]
    WorkbuddyAi(Action),
    /// Use the static adapter for nanobot.
    #[command(subcommand)]
    Nanobot(Action),
    /// Use the static adapter for UEBox.
    #[command(name = "uebox", subcommand)]
    Uebox(Action),
    /// Use the static adapter for zycode.
    #[command(subcommand)]
    Zycode(Action),
    /// Configure UOS AI's SQLite model catalogue.
    #[command(name = "uos-ai", subcommand)]
    UosAi(Action),
    /// Configure a local Nowledge Mem service.
    NowledgeMem(nowledge::Options),
    /// Connect PiG models and startup settings together.
    #[command(subcommand)]
    Pig(Action),
    /// Connect Pine models and startup settings together.
    #[command(subcommand)]
    Pine(Action),
    /// Connect Finch models.
    #[command(subcommand)]
    Finch(Action),
    /// Connect Aemeath models.
    #[command(subcommand)]
    Aemeath(Action),
    /// Connect Reeve models and defaultModel.
    #[command(subcommand)]
    Reeve(Action),
    /// Static adapter for @magpie-community/agent-openfish 0.1.0.
    #[command(name = "openfish", subcommand)]
    OpenFish(Action),
    /// Static adapter for @magpie-community/agent-chatcut 0.1.0.
    #[command(name = "chatcut", subcommand)]
    ChatCut(Action),
    /// Use the static adapter for @magpie-community/agent-pi-desktop 0.2.0 (no --model).
    #[command(name = "pi-desktop-app", subcommand)]
    PiDesktop(Action),
    /// Use the static adapter for MiniMax Design: @magpie-community/agent-minimax-design 0.1.0 on Windows, agent-minimax-design-mac 0.1.0 on macOS (no --model).
    #[command(name = "minimax-design", subcommand)]
    MinimaxDesign(Action),
}

#[derive(Subcommand)]
pub(crate) enum AgyAction {
    #[command(flatten)]
    Config(Action),
    /// Start the installed agy CLI with this binding. Pass arguments after --.
    Run {
        #[arg(last = true)]
        args: Vec<std::ffi::OsString>,
    },
}
#[derive(Subcommand)]
pub(crate) enum Action {
    /// Check the installed digest and show the intended changes without writing.
    Preview(Target),
    /// Apply the reviewed settings to the home configuration.
    Connect(Target),
    /// Check the local binding without launching the agent or contacting a provider.
    Status,
    /// Restore managed settings, even after the package has been removed.
    Disconnect,
}

#[derive(Args)]
pub(crate) struct Target {
    /// Gateway model, e.g. demo/alpha. Omit for agents that pick their own.
    #[arg(long)]
    model: Option<String>,
    /// Loopback gateway, e.g. 127.0.0.1:8787.
    #[arg(long)]
    listen: Option<SocketAddr>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recovery {
    original: Option<String>,
    applied: String,
    // During an atomic manifest refresh, either revision may be on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<String>,
    // The file connect wrote, for agents whose path depends on the environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    listen: Option<SocketAddr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_listen: Option<SocketAddr>,
}

impl Recovery {
    fn save(&self, path: &Path, new: bool) -> Result<(), String> {
        let data = serde_json::to_vec(self).map_err(|_| IO)?;
        paths::write_atomic(path, &data, new, Some(0o600)).map_err(|_| IO.into())
    }
}

fn read(path: &Path, limit: u64, private: bool) -> Result<Option<String>, String> {
    let meta = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(IO.into()),
    };
    if !meta.is_file() || meta.len() > limit {
        return Err(IO.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1
            || meta.uid() != unsafe { libc::geteuid() }
            || (private && meta.mode() & 0o077 != 0)
        {
            return Err(IO.into());
        }
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut data = String::new();
    fs::File::open(path)
        .map_err(|_| IO)?
        .take(limit + 1)
        .read_to_string(&mut data)
        .map_err(|_| IO)?;
    if data.len() as u64 > limit {
        return Err(IO.into());
    }
    Ok(Some(data))
}

fn reviewed_adapter(report: &Value) -> Option<Adapter> {
    ALL.into_iter().find(|kind| {
        let p = kind.package();
        if matches!(
            kind,
            Adapter::Deepzora | Adapter::ReasonixDesktop | Adapter::Nowledge | Adapter::Zycode
        ) {
            return report["sha256"] == p.digest
                && report["version"] == p.version
                && report["package"] == kind.npm()
                && report["entry"] == "./index.mjs";
        }
        if matches!(kind, Adapter::Nanobot | Adapter::Uebox | Adapter::UosAi)
            && report["review_only"] != true
        {
            return report["sha256"] == p.digest
                && report["package"] == kind.npm()
                && report["version"] == p.version
                && report["entry"] == "./index.mjs";
        }
        report["review_only"] == true
            && report["sha256"] == p.digest
            && report["review_files"]["agent"] == p.entry
    })
}

#[cfg(test)]
pub(super) fn adapter(report: &Value) -> Option<&'static str> {
    reviewed_adapter(report).map(|kind| kind.package().id)
}

pub(super) fn supported_here(report: &Value) -> bool {
    reviewed_adapter(report).is_some_and(|kind| {
        if matches!(kind, Adapter::Meowcode) {
            return cfg!(windows) || std::env::var_os("APPDATA").is_some_and(|v| !v.is_empty());
        }
        kind.design().is_none()
            || Adapter::design_here().map(|k| k.package().digest) == Some(kind.package().digest)
    })
}

pub(super) fn install_hint(report: &Value) -> Option<String> {
    let kind = reviewed_adapter(report)?;
    if !supported_here(report) {
        if matches!(kind, Adapter::Meowcode) {
            return Some("MeowCode requires Windows APPDATA. On Windows run magpie-rust agent meowcode preview --model PROVIDER/MODEL".into());
        }
        return Some(design_elsewhere(kind));
    }
    if matches!(kind, Adapter::Nowledge) {
        return Some("Use agent nowledge-mem preview --service 127.0.0.1:PORT --model PROVIDER/MODEL with a local Nowledge service".into());
    }
    let model = if kind.connect_only() {
        ""
    } else {
        " --model PROVIDER/MODEL"
    };
    Some(format!(
        "Review the package, then run magpie-rust agent {} preview{model}. The built-in adapter does not execute JavaScript.",
        kind.state_id()
    ))
}

fn verify(kind: Adapter) -> Result<(), String> {
    let pkg = kind.package();
    let install = || {
        format!(
            "install the reviewed package with magpie-rust plugin add @magpie-community/agent-{}@{}",
            match kind {
                Adapter::PiDesktop => "pi-desktop",
                Adapter::DesignWindows => "minimax-design",
                Adapter::DesignMac => "minimax-design-mac",
                _ => pkg.id,
            },
            pkg.version
        )
    };
    let store = state_path()?.with_file_name("plugin-packages");
    if !store.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(install());
    }
    let report = source::inspect_report(&store.join(pkg.digest), false).map_err(|_| install())?;
    if reviewed_adapter(&report).map(|k| k.package().digest) != Some(pkg.digest) {
        return Err(install());
    }
    Ok(())
}

// Keep state keyed to the client home, even if XDG_CONFIG_HOME later changes.
fn lock(home: &Path, id: &str) -> Result<fs::File, String> {
    let path = home.join(format!(".magpie-rust-{id}.lock"));
    let mut options = fs::OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(IO.into());
    }
    let file = options.open(path).map_err(|_| IO)?;
    fs2::FileExt::lock_exclusive(&file).map_err(|_| IO)?;
    Ok(file)
}

fn write_config(path: &Path, before: &Option<String>, after: Option<&str>) -> Result<(), String> {
    if read(path, LIMIT, false)? != *before {
        return Err("Agent settings changed during the operation; retry".into());
    }
    match after {
        Some(data) => paths::write_atomic(path, data.as_bytes(), before.is_none(), Some(0o600)),
        None => fs::remove_file(path),
    }
    .map_err(|_| "could not update agent settings".into())
}

fn execute(kind: Adapter, action: Action, home: &Path) -> Result<Value, String> {
    if !home.is_absolute() || !home.is_dir() {
        return Err("expected an existing absolute home directory".into());
    }
    if let Action::Preview(t) | Action::Connect(t) = &action {
        if !kind.built_in_catalog() {
            verify(kind)?;
        }
        match (kind.connect_only(), t.model.as_deref()) {
            (true, None) => {}
            (true, Some(_)) => {
                return Err("this agent picks its own model; omit --model".into());
            }
            (false, Some(m)) if super::super::qualified(m) => {}
            (false, _) => return Err("expected --model provider/model".into()),
        }
        let reg = crate::registry::load().map_err(|_| "cannot read the gateway registry")?;
        if reg.share.require_key_local
            || std::env::var("MAGPIE_RUST_REQUIRE_KEY_LOCAL")
                .is_ok_and(|s| !matches!(crate::parse_bool_flag(&s), Ok(false)))
        {
            return Err(
                "this adapter requires a loopback gateway without mandatory caller keys".into(),
            );
        }
        if kind.reads_catalog() {
            // The rows /v1/models serves, read from the local registry only.
            let catalog = kind.catalog(&reg)?;
            return apply_rows(kind, action, home, catalog["data"].as_array().ok_or(IO)?);
        }
    }
    if kind.reads_catalog() && matches!(action, Action::Status) {
        let reg = crate::registry::load().map_err(|_| "cannot read the gateway registry")?;
        let catalog = kind.catalog(&reg)?;
        return apply_rows(kind, action, home, catalog["data"].as_array().ok_or(IO)?);
    }
    apply(kind, action, home)
}

fn apply(kind: Adapter, action: Action, home: &Path) -> Result<Value, String> {
    apply_rows(kind, action, home, &[])
}

/// `rows` are the gateway's `/v1/models` rows, read only by agents that
/// declare the model list in their own file.
fn apply_rows(kind: Adapter, action: Action, home: &Path, rows: &[Value]) -> Result<Value, String> {
    if matches!(kind, Adapter::UosAi) {
        return uosai::apply(action, home, rows);
    }
    if matches!(kind, Adapter::Zycode) {
        return zycode::apply_entry(action, home, rows);
    }
    let path = kind.config(home)?;
    if matches!(
        kind,
        Adapter::Cowork | Adapter::Junie | Adapter::Workbuddy | Adapter::WorkbuddyAi
    ) {
        if matches!(kind, Adapter::Cowork) {
            config_home_matches(home, "CODELY_CLI_HOME", ".codely")?
        } else if matches!(kind, Adapter::Junie) {
            config_home_matches(home, "JUNIE_HOME", ".junie")?;
        }
        return catalog_agents::apply(kind, action, home, rows);
    }
    if matches!(kind, Adapter::Pig | Adapter::Pine) {
        return pair::apply(kind, action, home, &path, rows);
    }
    apply_at(
        kind,
        action,
        home,
        &path,
        rows,
        crate::background::active_gateway_listen,
    )
}

fn binding_address(target: &Target) -> Result<SocketAddr, String> {
    let addr = if let Some(explicit) = target.listen {
        explicit
    } else {
        let configured = std::env::var("MAGPIE_RUST_LISTEN")
            .unwrap_or_else(|_| "127.0.0.1:8787".into())
            .parse()
            .map_err(|_| "invalid MAGPIE_RUST_LISTEN")?;
        crate::clients::resolve_listen(None, configured, true)?
    };
    if !addr.ip().is_loopback() || addr.port() == 0 {
        return Err("Agent binding requires a loopback gateway with a nonzero port".into());
    }
    Ok(addr)
}

fn apply_at(
    kind: Adapter,
    action: Action,
    home: &Path,
    path: &Path,
    rows: &[Value],
    active_gateway: impl Fn() -> Option<SocketAddr>,
) -> Result<Value, String> {
    let id = kind.state_id();
    let path = path.to_owned();
    let backup = home.join(format!(".magpie-rust-{id}.restore.json"));
    let preview = matches!(action, Action::Preview(_));
    let _lock = matches!(action, Action::Connect(_) | Action::Disconnect)
        .then(|| lock(home, id))
        .transpose()?;
    let current = read(&path, LIMIT, false)?;
    let mut saved = read(&backup, LIMIT * 20, true)?
        .map(|text| serde_json::from_str::<Recovery>(&text).map_err(|_| IO))
        .transpose()?;
    let text = current.as_deref().unwrap_or_default();
    // A path that depends on APPDATA must stay the one connect wrote.
    let pinned = kind.design().is_some() || matches!(kind, Adapter::Meowcode | Adapter::Uebox);
    if pinned
        && let Some(r) = &saved
        && r.path.as_deref() != Some(path.as_path())
    {
        return Err("Agent settings folder changed since connect. Restore the original APPDATA or client data directory before disconnecting".into());
    }
    if let Some(r) = &mut saved
        && let Some(prior) = r.previous.take()
    {
        if !kind.refreshable() {
            return Err(IO.into());
        }
        let original = r.original.as_deref().unwrap_or_default();
        // Removing a card can leave the remaining entries byte-identical.
        // In that case the former file also matches the smaller subset.
        if (kind.restore(original, &r.applied, text).is_err()
            || (kind.design().is_some() && design_entries(text)? == design_entries(&prior)?)
            || (matches!(kind, Adapter::Reeve) && reeve::matches_prior(text, &prior, &r.applied)?))
            && kind.restore(original, &prior, text).is_ok()
        {
            r.applied = prior;
            r.listen = r.previous_listen;
        }
    }
    match action {
        Action::Status => {
            let state = match saved {
                None => "unmanaged",
                Some(ref r) if current == r.original => "restore_pending",
                Some(ref r)
                    if kind.check_format(text).is_ok()
                        && kind
                            .restore(r.original.as_deref().unwrap_or_default(), &r.applied, text)
                            .is_ok() =>
                {
                    "configured"
                }
                Some(_) => "conflict",
            };
            let mut report = json!({"state":state,"agent":id});
            if matches!(kind, Adapter::Nanobot | Adapter::Uebox) && state == "configured" {
                if matches!(kind, Adapter::Uebox) {
                    let doc: Value = serde_json::from_str(text).map_err(|_| IO)?;
                    report["selected"] = json!(nanobot_uebox::ue_selected(&doc).next().is_some());
                }
                let r = saved.as_ref().ok_or(IO)?;
                let addr = binding_address(&Target {
                    listen: Some(r.listen.ok_or(IO)?),
                    model: None,
                })?;
                let applied: Value = serde_json::from_str(&r.applied).map_err(|_| IO)?;
                let model = if matches!(kind, Adapter::Nanobot) {
                    let stored = applied["modelPresets"]["magpie"]["model"]
                        .as_str()
                        .ok_or(IO)?;
                    stored.strip_prefix("magpie/").unwrap_or(stored)
                } else {
                    ""
                };
                let stale = nanobot_uebox::edit(
                    kind,
                    r.original.as_deref().unwrap_or_default(),
                    addr,
                    model,
                    rows,
                )
                .map_or(true, |(expected, _)| expected != r.applied)
                    || matches!(crate::background::detect_active_gateway_listen(),crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() && a!=addr);
                report["listen"] = json!(addr);
                if !model.is_empty() {
                    report["model"] = json!(model)
                }
                report["refresh_required"] = json!(stale);
                if stale {
                    report["state"] = json!("stale");
                    report["refresh"] = json!("Run connect again to refresh the catalog")
                }
            }
            if matches!(kind, Adapter::Agy | Adapter::Meowcode) && state == "configured" {
                let r = saved.as_ref().ok_or(IO)?;
                let addr = binding_address(&Target {
                    listen: Some(r.listen.ok_or(IO)?),
                    model: None,
                })?;
                let current: Value = serde_json::from_str(text).map_err(|_| IO)?;
                let model = current[if matches!(kind, Adapter::Agy) {
                    "model"
                } else {
                    "providerId"
                }]
                .as_str()
                .and_then(|s| s.strip_prefix("magpie/"))
                .ok_or(IO)?;
                let want = if matches!(kind, Adapter::Agy) {
                    agy::edit("", addr, model, rows, &agy::settings(&path)?)
                } else {
                    meowcode::edit("", addr, model, rows)
                };
                let stale = want.map_or(true, |(expected, _)| {
                    kind.restore("", &expected, text).is_err()
                }) || matches!(crate::background::detect_active_gateway_listen(),crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() && a!=addr);
                report["listen"] = json!(addr);
                report["model"] = json!(format!("magpie/{model}"));
                report["refresh_required"] = json!(stale);
                if stale {
                    report["state"] = json!("stale");
                    report["refresh"] = json!("Run connect again with a visible model")
                }
            }
            if matches!(kind, Adapter::Deepzora | Adapter::ReasonixDesktop) && state == "configured"
            {
                let original = saved
                    .as_ref()
                    .ok_or(IO)?
                    .original
                    .as_deref()
                    .unwrap_or_default();
                desktop_toml::status(kind, original, text, rows, &mut report)?;
            }
            if let Some(mode) = kind.design()
                && state == "configured"
            {
                report["edition"] = json!(kind.npm());
                let entries = design_entries(text)?;
                let prior = entries
                    .first()
                    .and_then(|(_, e)| e["baseUrl"].as_str())
                    .ok_or(IO)?
                    .to_owned();
                let url = match active_gateway().filter(|a| a.ip().is_loopback()) {
                    Some(a) => format!("http://{a}/agent/minimax-design/v1"),
                    _ => prior,
                };
                let stale = design_catalog::connect(mode, &url, DESIGN_KEY, rows)
                    .map_or(true, |want| want != entries);
                report["refresh_required"] = json!(stale);
                if stale {
                    report["state"] = json!("stale");
                    report["refresh"] = json!(DESIGN_REFRESH);
                }
            }
            if matches!(kind, Adapter::Lorca) && state == "configured" {
                let doc: Value = serde_json::from_str(text).map_err(|_| IO)?;
                let prior = doc["custom"][lorca::PROVIDER]["base_url"]
                    .as_str()
                    .ok_or(IO)?
                    .to_owned();
                let url = match active_gateway().filter(|a| a.ip().is_loopback()) {
                    Some(a) => format!("http://{a}/agent/lorca/v1"),
                    _ => prior,
                };
                let want = lorca::provider(&url, LORCA_KEY, rows, 0);
                let stale = !lorca::current_matches(text, &want);
                report["refresh_required"] = json!(stale);
                if stale {
                    report["state"] = json!("stale");
                    report["refresh"] = json!(LORCA_REFRESH);
                }
            }
            if matches!(kind, Adapter::Finch) && state == "configured" {
                let stale = finch::stale(text, rows)?;
                report["refresh_required"] = json!(stale);
                if stale {
                    report["state"] = json!("stale");
                }
            }
            if matches!(kind, Adapter::Aemeath) && state == "configured" {
                let stale = aemeath::stale(text, rows)?;
                report["refresh_required"] = json!(stale);
                if stale {
                    report["state"] = json!("stale");
                }
            }
            if matches!(kind, Adapter::Reeve) && state == "configured" {
                let r = saved.as_ref().ok_or(IO)?;
                let original = r.original.as_deref().unwrap_or_default();
                let clean = kind.restore(original, &r.applied, text)?;
                let stale = reeve::stale(&clean, text, rows)?;
                report["refresh_required"] = json!(stale);
                if stale {
                    report["state"] = json!("stale");
                }
            }
            if matches!(
                kind,
                Adapter::ChatCut | Adapter::OpenFish | Adapter::BestAgent | Adapter::Freehand
            ) && state == "configured"
            {
                desktop::status(kind, text, saved.as_ref().ok_or(IO)?, rows, &mut report)?;
            }
            if matches!(kind, Adapter::Kilo | Adapter::Wave) && state == "configured" {
                let doc = crate::mcp_client::jsonc::parse_value(text).map_err(|_| IO)?;
                let (have, model, prior) = if matches!(kind, Adapter::Kilo) {
                    let have = doc["provider"]["magpie"].clone();
                    let model = doc["model"]
                        .as_str()
                        .and_then(|m| m.strip_prefix("magpie/"));
                    let prior = have["options"]["baseURL"].as_str();
                    (
                        have.clone(),
                        model.map(str::to_owned),
                        prior.map(str::to_owned),
                    )
                } else {
                    let have = doc[wave::MODE].clone();
                    let model = have["ai:model"].as_str().map(str::to_owned);
                    let prior = wave::base_of(&have).map(str::to_owned);
                    (have, model, prior)
                };
                let (model, prior) = model.zip(prior).ok_or(IO)?;
                let url = match active_gateway().filter(|a| a.ip().is_loopback()) {
                    Some(a) => format!("http://{a}/agent/{id}/v1"),
                    _ => prior,
                };
                let listed = catalog_rows::find(rows, &model);
                let want = match (kind, listed) {
                    (Adapter::Kilo, Some(_)) => Some(kilo::provider(&url, KILO_KEY, rows).value()),
                    (_, Some(row)) => Some(wave::mode(&url, WAVE_KEY, row).value()),
                    (_, None) => None,
                };
                let stale = want.as_ref() != Some(&have);
                report["model"] = json!(model);
                report["refresh_required"] = json!(stale);
                if stale {
                    report["state"] = json!("stale");
                    report["refresh"] = json!(if matches!(kind, Adapter::Kilo) {
                        KILO_REFRESH
                    } else {
                        WAVE_REFRESH
                    });
                    if listed.is_none() {
                        report["model_missing"] = json!(true);
                    }
                }
            }
            if matches!(kind, Adapter::PiDesktop) && state == "configured" {
                report["refresh"] = json!(PI_REFRESH);
                let doc: Value = serde_json::from_str(text).map_err(|_| IO)?;
                report["baseUrl"] = doc["magpie"]["baseUrl"].clone();
                let prior = report["baseUrl"].as_str().ok_or(IO)?;
                let url = match active_gateway().filter(|a| a.ip().is_loopback()) {
                    Some(a) => format!("http://{a}/agent/pi-desktop-app/v1"),
                    _ => prior.to_owned(),
                };
                let desired = pi_manifest::manifest(&url, PI_KEY, rows)?;
                let changed =
                    doc["contributes"]["providers"] != desired["contributes"]["providers"];
                report["refresh_required"] = json!(changed);
                if changed {
                    report["state"] = json!("stale");
                }
            }
            Ok(report)
        }
        Action::Disconnect => {
            let Some(r) = saved else {
                return Ok(json!({"state":"unmanaged"}));
            };
            if matches!(kind, Adapter::Uebox) && current != r.original {
                let doc: Value = serde_json::from_str(text).map_err(|_| IO)?;
                if nanobot_uebox::ue_selected(&doc).next().is_some() {
                    return Err(
                        "Change or clear UEBox roles using magpie before disconnecting".into(),
                    );
                }
            }
            if current != r.original {
                let restored =
                    kind.restore(r.original.as_deref().unwrap_or_default(), &r.applied, text)?;
                let after = if restored.is_empty() && r.original.is_none() {
                    None
                } else {
                    Some(restored.as_str())
                };
                write_config(&path, &current, after)?;
            }
            fs::remove_file(backup).map_err(
                |_| "settings restored; run disconnect again to remove the recovery record",
            )?;
            Ok(json!({"state":"disconnected","restart":match kind {
                Adapter::Aider=>"Restart Aider",
                Adapter::Deepzora=>"Restart deepzora",
                Adapter::ReasonixDesktop=>"Restart reasonix",
                Adapter::Freefall=>"Restart freefall serve",
                Adapter::Rhino=>"Start a new turn in the Rhino panel",
                Adapter::Type4me=>"The next dictation uses the restored settings",
                Adapter::OpenCodeReview=>"The next ocr run uses the restored settings",
                Adapter::Bub=>"Restart bub gateway and open bub chat sessions",
                Adapter::Eta=>"Fully quit and reopen Eta",
                Adapter::PiDesktop=>"Pi-Desktop keeps the cards it last read until it restarts; to remove them, uninstall Magpie Gateway under Extensions",
                Adapter::DesignWindows | Adapter::DesignMac=>"Reopen MiniMax Design. Its other custom models are unchanged",
                Adapter::Lorca=>"Fully quit and reopen Lorca. Its other custom providers are unchanged",
                Adapter::Kilo=>"Restart Kilo. Its other providers and settings are unchanged",
                Adapter::ChatCut=>"Start a new ChatCut session",
                Adapter::OpenFish=>"Restart OpenFish",
                Adapter::Pig | Adapter::Pine=> "Start a fresh session",
                Adapter::Finch=>"Finch syncs automatically",
                Adapter::Aemeath=>"Restart Aemeath to load the restored settings",
                Adapter::Reeve=>"Reeve reloads models on the next turn",
                Adapter::Wave=>"Wave reloads waveai.json; pick another mode in Wave AI if Magpie was selected",
                Adapter::Freehand=>"Start a new FreeHand session",
                Adapter::BestAgent=>"Restart Best Agent",
                Adapter::Meowcode=>"Restart MeowCode",
                Adapter::Agy=>"Restart agy",
                Adapter::Cowork=>"Restart Cowork",
                Adapter::Junie=>"Restart Junie",
                Adapter::Workbuddy | Adapter::WorkbuddyAi=>"Restart WorkBuddy",
                Adapter::Nanobot=>"Restart nanobot",
                Adapter::Uebox=>"Restart UEBox",
                Adapter::Nowledge=> unreachable!(),
                Adapter::Zycode=>"Restart zycode",
                Adapter::UosAi=>"Restart UOS AI",
            }}))
        }
        Action::Preview(target) | Action::Connect(target) => {
            let addr = binding_address(&target)?;
            let model = target.model.as_deref().unwrap_or_default();
            // Keep a Lorca-selected default at the front on a repeated connect.
            // When refreshing, retain it if the user moved it and it still exists.
            let mut reordered;
            let mut rows = rows;
            if matches!(kind, Adapter::Lorca)
                && let Some(r) = &saved
            {
                kind.restore(r.original.as_deref().unwrap_or_default(), &r.applied, text)?;
                let base = format!("http://{addr}/agent/lorca/v1");
                if lorca::current_matches(text, &lorca::provider(&base, LORCA_KEY, rows, 0)) {
                    return Ok(json!({"state":"configured","changed":false}));
                }
                let current: Value = serde_json::from_str(text).map_err(|_| IO)?;
                let previous: Value = serde_json::from_str(&r.applied).map_err(|_| IO)?;
                let first = &current["custom"][lorca::PROVIDER]["models"][0]["id"];
                if first.is_string()
                    && first != &previous["custom"][lorca::PROVIDER]["models"][0]["id"]
                    && let Some(i) = rows.iter().position(|m| m["id"] == *first)
                {
                    reordered = rows.to_vec();
                    reordered[..=i].rotate_right(1);
                    rows = &reordered;
                }
            }
            // Rebuild the dynamic set from a clean copy in memory. This
            // removes obsolete overflow entries without touching user models.
            let cleaned;
            let input = if matches!(
                kind,
                Adapter::Nanobot
                    | Adapter::Uebox
                    | Adapter::Agy
                    | Adapter::Meowcode
                    | Adapter::OpenFish
                    | Adapter::ChatCut
                    | Adapter::Freehand
                    | Adapter::BestAgent
                    | Adapter::Finch
                    | Adapter::Aemeath
                    | Adapter::Reeve
                    | Adapter::Deepzora
                    | Adapter::ReasonixDesktop
            ) {
                if !text.is_empty() {
                    kind.check_format(text)?;
                }
                if let Some(r) = &saved {
                    cleaned =
                        kind.restore(r.original.as_deref().unwrap_or_default(), &r.applied, text)?;
                    cleaned.as_str()
                } else {
                    text
                }
            } else if let Some(mode) = kind.design() {
                if !text.trim().is_empty() {
                    kind.check_format(text)?;
                }
                if let Some(r) = &saved {
                    cleaned =
                        kind.restore(r.original.as_deref().unwrap_or_default(), &r.applied, text)?;
                    if !design_entries(&cleaned)?.is_empty() {
                        return Err(
                            "A new user-custom-magpie entry conflicts with the refresh".into()
                        );
                    }
                    let base = format!("http://{addr}/agent/minimax-design/v1");
                    if design_catalog::connect(mode, &base, DESIGN_KEY, rows)?
                        == design_entries(text)?
                    {
                        return Ok(json!({"state":"configured","changed":false}));
                    }
                    cleaned.as_str()
                } else {
                    if !design_entries(text)?.is_empty() {
                        return Err("hub-config.json already contains a user-custom-magpie entry. Resolve it in MiniMax Design before connecting.".into());
                    }
                    text
                }
            } else {
                text
            };
            let overlay = matches!(
                kind,
                Adapter::Agy | Adapter::Meowcode | Adapter::Nanobot | Adapter::Uebox
            );
            if overlay && !input.is_empty() {
                let doc: Value = serde_json::from_str(input).map_err(|_| IO)?;
                if kind
                    .keys()
                    .iter()
                    .any(|k| doc.pointer(&format!("/{}", k.join("/"))).is_some())
                {
                    return Err("Existing overlay contains managed keys".into());
                }
            }
            let base = matches!(kind, Adapter::Agy)
                .then(|| agy::settings(&path))
                .transpose()?;
            let edit = |input: &str| match &base {
                Some(b) => agy::edit(input, addr, model, rows, b),
                None => kind.edit(input, addr, model, rows),
            };
            let (applied, mut report) = edit(input)?;
            if overlay {
                kind.check_format(&applied)?;
            }
            if kind.restore(input, &applied, &applied)? != input {
                return Err("Agent settings cannot be restored exactly".into());
            }
            if applied.len() as u64 > LIMIT {
                return Err(IO.into());
            }
            if let Some(mut r) = saved {
                let original = r.original.as_deref().unwrap_or_default();
                let before = kind.restore(original, &r.applied, text)?;
                if applied == text && (!overlay || r.listen == Some(addr)) {
                    return Ok(json!({"state":"configured","changed":false}));
                }
                if !kind.refreshable() {
                    return Err("Agent already has a binding; disconnect before changing it".into());
                }
                // Use the original file as the template so that later user
                // fields are never claimed as part of the managed snapshot.
                let (template, _) = if matches!(kind, Adapter::Lorca) {
                    kind.lorca_edit(original, addr, rows, lorca::created_at(text))?
                } else {
                    edit(original)?
                };
                if template.len() as u64 > LIMIT
                    || kind.restore(original, &template, &applied)? != before
                {
                    return Err("Agent refresh would change unrelated settings".into());
                }
                if !preview {
                    if overlay {
                        r.previous_listen = r.listen.replace(addr);
                    }
                    r.previous = Some(std::mem::replace(&mut r.applied, template));
                    r.save(&backup, false)?;
                    write_config(&path, &current, Some(&applied))?;
                    r.previous = None;
                    r.previous_listen = None;
                    r.save(&backup, false)?;
                }
                report["state"] = json!(if preview { "preview" } else { "configured" });
                report["changed"] = json!(true);
                return Ok(report);
            }
            if applied == text {
                return Err(
                    "equivalent settings already exist outside Magpie-Rust; refusing to claim them"
                        .into(),
                );
            }
            // Never take over a connection Eta already has; the original leaves
            // existing Eta credentials untouched.
            if matches!(kind, Adapter::Eta)
                && serde_json::from_str::<Value>(text)
                    .is_ok_and(|v| ETA_KEYS.iter().any(|k| v.get(k[0]).is_some()))
            {
                return Err(
                    "magpie.json already has an Eta connection; move it aside before connecting"
                        .into(),
                );
            }
            // Never take over a custom:magpie provider that is already there.
            if matches!(kind, Adapter::Lorca) && lorca::taken(text) {
                return Err(
                    "credentials.json already has a custom:magpie provider; remove or rename it in Lorca before connecting"
                        .into(),
                );
            }
            // Never take over a provider or mode named magpie that is already there.
            if let Ok(doc) = crate::mcp_client::jsonc::parse_value(text) {
                if matches!(kind, Adapter::Kilo) && doc["provider"].get("magpie").is_some() {
                    return Err(
                        "kilo.jsonc already has a provider named magpie; remove or rename it before connecting"
                            .into(),
                    );
                }
                if matches!(kind, Adapter::Wave) && doc.get(wave::MODE).is_some() {
                    return Err(
                        "waveai.json already has a magpie mode; remove or rename it before connecting"
                            .into(),
                    );
                }
            }
            // Never take over a manifest someone else wrote there.
            if matches!(kind, Adapter::PiDesktop)
                && serde_json::from_str::<Value>(text)
                    .is_ok_and(|v| PI_KEYS.iter().any(|k| v.get(k[0]).is_some()))
            {
                return Err(
                    "the Pi-Desktop plugin folder already has a manifest; move it aside before connecting"
                        .into(),
                );
            }
            if !preview {
                let r = Recovery {
                    original: current.clone(),
                    applied,
                    previous: None,
                    path: pinned.then(|| path.clone()),
                    listen: overlay.then_some(addr),
                    previous_listen: None,
                };
                r.save(&backup, true)?;
                if let Err(e) = write_config(&path, &current, Some(&r.applied)) {
                    fs::remove_file(backup)
                        .map_err(|_| "write failed; run disconnect to recover")?;
                    return Err(e);
                }
            }
            report["state"] = json!(if preview { "preview" } else { "configured" });
            Ok(report)
        }
    }
}

pub(crate) fn run(agent: Agent, home: Option<PathBuf>) -> Result<(), String> {
    let (kind, action) = match agent {
        Agent::KimiWork(action) => return action.run(),
        Agent::Aider(a) => (Adapter::Aider, a),
        Agent::Deepzora(a) => (Adapter::Deepzora, a),
        Agent::ReasonixDesktop(a) => (Adapter::ReasonixDesktop, a),
        Agent::Freefall(a) => (Adapter::Freefall, a),
        Agent::Rhino(a) => (Adapter::Rhino, a),
        Agent::Type4me(a) => (Adapter::Type4me, a),
        Agent::Opencodereview(a) => (Adapter::OpenCodeReview, a),
        Agent::Bub(a) => (Adapter::Bub, a),
        Agent::Eta(a) => (Adapter::Eta, a),
        Agent::Lorca(a) => (Adapter::Lorca, a),
        Agent::Kilo(a) => (Adapter::Kilo, a),
        Agent::ChatCut(a) => (Adapter::ChatCut, a),
        Agent::OpenFish(a) => (Adapter::OpenFish, a),
        Agent::Pig(a) => (Adapter::Pig,a),
        Agent::Pine(a) => (Adapter::Pine,a),
        Agent::Finch(a) => (Adapter::Finch,a),
        Agent::Aemeath(a) => (Adapter::Aemeath,a),
        Agent::Reeve(a) => (Adapter::Reeve,a),
        Agent::Wave(a) => (Adapter::Wave, a),
        Agent::Freehand(a) => (Adapter::Freehand, a),
        Agent::Best(a) => (Adapter::BestAgent, a),
        Agent::Meowcode(a) => (Adapter::Meowcode, a),
        Agent::Agy(AgyAction::Run{args}) =>return agy::launch(&home.or_else(std::env::home_dir).ok_or("set --home")?,args), Agent::Agy(AgyAction::Config(a)) => (Adapter::Agy, a),
        Agent::Cowork(a) => (Adapter::Cowork, a),
        Agent::Junie(a) => (Adapter::Junie, a),
        Agent::Workbuddy(a) => (Adapter::Workbuddy, a),
        Agent::WorkbuddyAi(a) => (Adapter::WorkbuddyAi, a),
        Agent::Nanobot(a) => (Adapter::Nanobot, a),
        Agent::Uebox(a) => (Adapter::Uebox, a),
        Agent::NowledgeMem(options) => return nowledge::run(options, home.or_else(std::env::home_dir).ok_or(IO)?),
        Agent::Zycode(a) => (Adapter::Zycode, a),
        Agent::UosAi(a) => (Adapter::UosAi, a),
        Agent::PiDesktop(a) => (Adapter::PiDesktop, a),
        Agent::MinimaxDesign(a) => (
            Adapter::design_here().ok_or(
                "MiniMax Design has editions for Windows and macOS only; nothing was changed on this computer",
            )?,
            a,
        ),
    };
    let home = home.or_else(std::env::home_dir).ok_or("set --home")?;
    if matches!(kind, Adapter::Deepzora) {
        config_home_matches(&home, "DEEPZORA_HOME", ".deepzora")?;
    }
    if matches!(kind, Adapter::ReasonixDesktop) {
        config_home_matches(&home, "REASONIX_HOME", ".reasonix")?;
    }
    if matches!(kind, Adapter::Bub) {
        config_home_matches(&home, "BUB_HOME", ".bub")?;
    } else if matches!(kind, Adapter::Freehand) {
        config_home_matches(&home, "FREEHAND_HOME", ".freehand")?;
    } else if matches!(kind, Adapter::OpenFish) {
        config_home_matches(&home, "OPENFISH_HOME", ".openfish")?;
    }
    if matches!(kind, Adapter::BestAgent)
        && let Some(path) = std::env::var_os("BEST_AGENT_PROVIDER_CONFIG")
        && Path::new(&path) != home.join(".best-agent/provider.json")
    {
        return Err(
            "BEST_AGENT_PROVIDER_CONFIG differs from the reviewed provider.json path".into(),
        );
    }
    let mut report = execute(kind, action, &home)?;
    let watched: &[&str] = match kind {
        Adapter::Freefall => &[
            "FREEFALL_PROVIDER",
            "FREEFALL_OPENAI_COMPATIBLE_BASE_URL",
            "OPENAI_COMPATIBLE_API_KEY",
        ],
        // Bub reads BUB_* environment variables before config.yml.
        Adapter::Bub => &[
            "BUB_HOME",
            "BUB_MODEL",
            "BUB_PROVIDERS",
            "BUB_FALLBACK_MODELS",
            "BUB_API_KEY",
            "BUB_API_BASE",
            "BUB_MAGPIE_API_KEY",
            "BUB_MAGPIE_API_BASE",
        ],
        // Each moves or overrides the file the originals write.
        Adapter::Kilo => &[
            "KILO_CONFIG",
            "KILO_CONFIG_DIR",
            "KILO_CONFIG_CONTENT",
            "XDG_CONFIG_HOME",
        ],
        Adapter::OpenFish => &[
            "OPENFISH_HOME",
            "OPENFISH_PROVIDER",
            "OPENFISH_BASE_URL",
            "OPENFISH_API_KEY",
            "OPENFISH_MODEL",
        ],
        Adapter::Wave => &["WAVETERM_CONFIG_HOME", "WAVETERM_HOME", "XDG_CONFIG_HOME"],
        _ => &[],
    };
    if matches!(report["state"].as_str(), Some("preview" | "configured")) {
        // The client may run in a different shell. Never read out a variable's value.
        let overrides: Vec<_> = watched
            .iter()
            .filter(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
            .collect();
        if !overrides.is_empty() {
            report["check_environment"] = json!(overrides);
        }
        // Files the agent reads after the one written, which win over it.
        let later: &[&str] = match kind {
            Adapter::Kilo => &[".config/kilo/opencode.json", ".config/kilo/opencode.jsonc"],
            // Wave keeps using the legacy folder while it holds wave.lock.
            Adapter::Wave => &[".waveterm/wave.lock"],
            _ => &[],
        };
        let found: Vec<_> = later
            .iter()
            .filter(|f| home.join(f).symlink_metadata().is_ok())
            .map(|f| format!("~/{f}"))
            .collect();
        if !found.is_empty() {
            report["check_files"] = json!(found);
        }
    }
    println!("{report}");
    Ok(())
}

/// Only operate on the reviewed path when the client overrides its config root.
fn config_home_matches(home: &Path, var: &str, dir: &str) -> Result<(), String> {
    let Some(raw) = std::env::var_os(var) else {
        return Ok(());
    };
    let raw = PathBuf::from(raw);
    let expanded = match raw.strip_prefix("~") {
        Ok(rest) => std::env::home_dir().ok_or(IO)?.join(rest),
        Err(_) => raw,
    };
    let want = home.join(dir);
    let same = expanded == want
        || matches!((expanded.canonicalize(), want.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if same {
        Ok(())
    } else {
        Err(format!(
            "{var} points somewhere other than <home>/{dir}; unset it for this command and the client, or use --home with the matching parent"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn apply(action: Action, home: &Path) -> Result<Value, String> {
        super::apply(Adapter::Aider, action, home)
    }
    fn target() -> Target {
        Target {
            model: Some("demo/alpha".into()),
            listen: Some("127.0.0.1:9876".parse().unwrap()),
        }
    }
    #[test]
    fn finch_disconnect_preserves_later_edits() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let kind = Adapter::Finch;
        let path = kind.config(home).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = r#"{"defaultModel":"own","models":[],"extra":1}"#;
        std::fs::write(&path, original).unwrap();
        let rows = [json!({"id":"demo/alpha","context_window":32000})];
        let run = |action| super::apply_rows(kind, action, home, &rows).unwrap();
        run(Action::Connect(target()));
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc["later"] = json!(9);
        std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        run(Action::Disconnect);
        let mut want: Value = serde_json::from_str(original).unwrap();
        want["later"] = json!(9);
        assert_eq!(
            serde_json::from_str::<Value>(&std::fs::read_to_string(&path).unwrap()).unwrap(),
            want
        );
        std::fs::remove_file(&path).unwrap();
        run(Action::Connect(target()));
        run(Action::Disconnect);
        assert!(!path.exists());
    }
    #[test]
    fn aemeath_disconnect_preserves_later_edits() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let kind = Adapter::Aemeath;
        let path = kind.config(home).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original =
            r#"{"models":{"default":"own","providers":{"Magpie":{"extra":5,"driver":"custom"}}}}"#;
        std::fs::write(&path, original).unwrap();
        let rows = [json!({"id":"demo/alpha","context_window":32000})];
        let run = |action| super::apply_rows(kind, action, home, &rows).unwrap();
        run(Action::Connect(target()));
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc["later"] = json!(9);
        std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        run(Action::Disconnect);
        let mut want: Value = serde_json::from_str(original).unwrap();
        want["later"] = json!(9);
        assert_eq!(
            serde_json::from_str::<Value>(&std::fs::read_to_string(&path).unwrap()).unwrap(),
            want
        );
        std::fs::remove_file(&path).unwrap();
        run(Action::Connect(target()));
        run(Action::Disconnect);
        assert!(!path.exists());
    }
    #[test]
    fn preview_connect_repeat_and_remove() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let path = h.join(".aider.conf.yml");
        let run = |a| apply(a, h).unwrap();
        assert_eq!(run(Action::Preview(target()))["state"], "preview");
        assert_eq!(fs::read_dir(h).unwrap().count(), 0);
        assert_eq!(run(Action::Connect(target()))["state"], "configured");
        let first = fs::read(&path).unwrap();
        assert_eq!(run(Action::Connect(target()))["changed"], false);
        assert_eq!(first, fs::read(&path).unwrap());
        assert_eq!(run(Action::Status)["state"], "configured");
        assert_eq!(run(Action::Disconnect)["state"], "disconnected");
        assert!(!path.exists());
        assert_eq!(run(Action::Disconnect)["state"], "unmanaged");
    }
    #[test]
    fn unrelated_changes_survive_but_managed_drift_stops_restore() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let path = h.join(".aider.conf.yml");
        let backup = h.join(".magpie-rust-aider.restore.json");
        let input = "# user\nopenai-api-key: FAKE_ORIGINAL\npretty: false\n";
        fs::write(&path, input).unwrap();
        let preview = apply(Action::Preview(target()), h).unwrap();
        assert!(!preview.to_string().contains("FAKE_ORIGINAL"));
        assert_eq!(fs::read_to_string(&path).unwrap(), input);
        apply(Action::Connect(target()), h).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(&backup).unwrap().mode() & 0o777, 0o600);
        }
        let wired = fs::read_to_string(&path).unwrap();
        let drift = wired.replace(KEY, "FAKE_HAND_EDIT");
        assert_ne!(wired, drift);
        fs::write(&path, &drift).unwrap();
        assert_eq!(apply(Action::Status, h).unwrap()["state"], "conflict");
        assert!(apply(Action::Disconnect, h).is_err());
        assert!(backup.is_file());
        assert_eq!(fs::read_to_string(&path).unwrap(), drift);
        fs::write(&path, format!("{wired}auto-commits: false\n")).unwrap();
        apply(Action::Disconnect, h).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{input}auto-commits: false\n")
        );
        assert!(!backup.exists());
    }
    #[test]
    fn refuses_nonlocal_routes_and_preserves_unowned_settings() {
        let h = tempfile::tempdir().unwrap();
        let path = h.path().join(".aider.conf.yml");
        fs::write(&path, "pretty: true\n").unwrap();
        for addr in ["127.0.0.1:0", "192.0.2.2:80"] {
            let mut arg = target();
            arg.listen = Some(addr.parse().unwrap());
            assert!(apply(Action::Connect(arg), h.path()).is_err());
        }
        assert!(apply(Action::Disconnect, h.path()).is_ok());
        assert_eq!(fs::read_to_string(path).unwrap(), "pretty: true\n");
    }
}

/// The agents' install hint for a MiniMax Design edition that is not for this computer.
fn design_elsewhere(kind: Adapter) -> String {
    match Adapter::design_here() {
        Some(here) => format!(
            "{} is the {} edition of MiniMax Design and is not used here. Run magpie-rust plugin add {}@{} instead, then magpie-rust agent minimax-design preview",
            kind.npm(),
            if matches!(kind, Adapter::DesignMac) { "macOS" } else { "Windows" },
            here.npm(),
            here.package().version
        ),
        None => "MiniMax Design has editions for Windows and macOS only; magpie-rust agent minimax-design is not available on this computer".into(),
    }
}

const DESIGN_ENTRY: &str = "user-custom-magpie";

/// `config.customModels.<name>` as a path, for the names design_catalog writes.
fn design_path(dotted: &str) -> Result<[&str; 3], &'static str> {
    let name = dotted
        .strip_prefix("config.customModels.")
        .filter(|n| design_index(n).is_some())
        .ok_or(IO)?;
    Ok(["config", "customModels", name])
}

/// 1 for user-custom-magpie, N for user-custom-magpie-N (N >= 2, no leading zero).
fn design_index(name: &str) -> Option<usize> {
    let rest = name.strip_prefix(DESIGN_ENTRY)?;
    if rest.is_empty() {
        return Some(1);
    }
    let digits = rest.strip_prefix('-')?;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|n| *n >= 2)
}

/// Every config.customModels entry whose name design_catalog could write,
/// in file order, as dotted keys. Refuses a file that is not strict JSON
/// or whose config or customModels is not an object.
fn design_entries(text: &str) -> Result<Vec<(String, Value)>, &'static str> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let doc: Value = crate::mcp_client::jsonc::parse_value(text).map_err(|_| IO)?;
    serde_json::from_str::<serde::de::IgnoredAny>(text)
        .map_err(|_| "MiniMax Design requires plain JSON in hub-config.json")?;
    let obj = doc
        .as_object()
        .ok_or("hub-config.json is not a JSON object")?;
    let Some(config) = obj.get("config") else {
        return Ok(Vec::new());
    };
    let config = config
        .as_object()
        .ok_or("hub-config.json has an unexpected config value")?;
    let Some(models) = config.get("customModels") else {
        return Ok(Vec::new());
    };
    let models = models
        .as_object()
        .ok_or("hub-config.json has an unexpected config.customModels value")?;
    // serde_json keeps keys sorted; put them in their numeric order.
    let mut found: Vec<(usize, String, Value)> = models
        .iter()
        .filter_map(|(k, v)| {
            design_index(k).map(|i| (i, format!("config.customModels.{k}"), v.clone()))
        })
        .collect();
    found.sort_by_key(|(i, ..)| *i);
    Ok(found.into_iter().map(|(_, k, v)| (k, v)).collect())
}

/// The entry names a recovery record's applied file holds, checked: the
/// original had none of them, and they run user-custom-magpie, -2, … -N
/// without a gap, as design_catalog writes them.
fn design_keys(original: &str, applied: &str) -> Result<Vec<String>, &'static str> {
    const STATE: &str = "saved MiniMax Design state is inconsistent";
    if !design_entries(original).map_err(|_| STATE)?.is_empty() {
        return Err(STATE);
    }
    let keys: Vec<String> = design_entries(applied)
        .map_err(|_| STATE)?
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let contiguous = keys
        .iter()
        .enumerate()
        .all(|(i, k)| design_path(k).ok().and_then(|p| design_index(p[2])) == Some(i + 1));
    if keys.is_empty() || !contiguous {
        return Err(STATE);
    }
    Ok(keys)
}

/// `%APPDATA%` as path parts below `home`, then `@hilo/desktop`. APPDATA
/// must be absolute, plain and inside the home; unset, it is the Windows
/// default `<home>/AppData/Roaming`.
fn meowcode_appdata(
    home: &Path,
    appdata: Option<std::ffi::OsString>,
) -> Result<Vec<String>, String> {
    if !cfg!(windows) && appdata.as_ref().is_none_or(|v| v.is_empty()) {
        return Err("MeowCode requires Windows APPDATA".into());
    }
    roaming_parts(home, appdata, ["MeowCode", "agent"])
}
fn design_appdata(home: &Path, appdata: Option<std::ffi::OsString>) -> Result<Vec<String>, String> {
    roaming_parts(home, appdata, ["@hilo", "desktop"])
}
fn roaming_parts<const N: usize>(
    home: &Path,
    appdata: Option<std::ffi::OsString>,
    suffix: [&str; N],
) -> Result<Vec<String>, String> {
    use std::path::Component;
    let base = appdata
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Roaming"));
    let outside = || {
        "APPDATA must be an absolute folder inside the home directory; no configuration changed"
            .to_owned()
    };
    if !base.is_absolute()
        || base
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(outside());
    }
    let rel = base.strip_prefix(home).map_err(|_| outside())?;
    let mut parts: Vec<String> = Vec::new();
    for c in rel.components() {
        let Component::Normal(part) = c else {
            return Err(outside());
        };
        parts.push(part.to_str().ok_or_else(outside)?.to_owned());
    }
    parts.extend(suffix.map(str::to_owned));
    Ok(parts)
}

#[cfg(test)]
mod tests_bub;
#[cfg(test)]
mod tests_design;
#[cfg(test)]
mod tests_eta;
#[cfg(test)]
mod tests_freefall;
#[cfg(test)]
mod tests_json;
#[cfg(test)]
mod tests_kilo_wave;
#[cfg(test)]
mod tests_lorca;
#[cfg(test)]
mod tests_pi;
