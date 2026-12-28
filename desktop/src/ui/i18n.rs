//! Lightweight zero-dependency i18n lookup (`en` baseline + `pt-BR` core catalog).

use serde::{Deserialize, Serialize};

/// Supported desktop UI locales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DesktopLocale {
    #[default]
    #[serde(rename = "en")]
    En,
    #[serde(rename = "pt-BR")]
    PtBr,
}

impl DesktopLocale {
    pub const ALL: [Self; 2] = [Self::En, Self::PtBr];

    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::PtBr => "pt-BR",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::PtBr => "Português (Brasil)",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pt" | "pt-br" | "pt_br" => Self::PtBr,
            _ => Self::En,
        }
    }
}

/// Look up a UI label for `locale`, falling back to English.
#[must_use]
pub fn tr(locale: DesktopLocale, key: &'static str) -> &'static str {
    if locale == DesktopLocale::PtBr
        && let Some(pt) = lookup_pt_br(key)
    {
        return pt;
    }
    lookup_en(key).unwrap_or(key)
}

fn lookup_en(key: &str) -> Option<&'static str> {
    Some(match key {
        "nav.home" => "Home",
        "nav.libraries" => "Libraries",
        "nav.collections" => "Collections",
        "nav.likes" => "Likes",
        "nav.history" => "History",
        "nav.ao3" => "AO3 Hub",
        "nav.translations" => "Translations",
        "nav.search" => "Search",
        "nav.settings" => "Settings",
        "nav.account" => "Account",
        "nav.admin" => "Admin",
        "nav.quit_core" => "Quit Core (Ctrl+Q)",
        "space.watch" => "Watch",
        "space.read" => "Read",
        "status.online" => "Online",
        "status.connecting" => "Connecting…",
        "status.auth_required" => "Sign in",
        "status.offline" => "Offline",
        "settings.title" => "Settings",
        "settings.appearance" => "Appearance",
        "settings.playback" => "Playback",
        "settings.account" => "Account",
        "admin.title" => "Admin Dashboard",
        "common.back" => "← Back",
        "common.cancel" => "Cancel",
        "common.save" => "Save",
        "common.delete" => "Delete",
        "common.retry" => "Retry",
        "common.close" => "Close",
        "common.confirm" => "Confirm",
        "common.load_more" => "Load more",
        "common.sync_now" => "Sync now",
        _ => return None,
    })
}

fn lookup_pt_br(key: &str) -> Option<&'static str> {
    Some(match key {
        "nav.home" => "Início",
        "nav.libraries" => "Bibliotecas",
        "nav.collections" => "Coleções",
        "nav.likes" => "Curtidos",
        "nav.history" => "Histórico",
        "nav.ao3" => "AO3 Hub",
        "nav.translations" => "Traduções",
        "nav.search" => "Buscar",
        "nav.settings" => "Configurações",
        "nav.account" => "Conta",
        "nav.admin" => "Admin",
        "nav.quit_core" => "Encerrar Núcleo (Ctrl+Q)",
        "space.watch" => "Assistir",
        "space.read" => "Ler",
        "status.online" => "Online",
        "status.connecting" => "Conectando…",
        "status.auth_required" => "Entrar",
        "status.offline" => "Offline",
        "settings.title" => "Configurações",
        "settings.appearance" => "Aparência",
        "settings.playback" => "Reprodução",
        "settings.account" => "Conta",
        "admin.title" => "Painel Admin",
        "common.back" => "← Voltar",
        "common.cancel" => "Cancelar",
        "common.save" => "Salvar",
        "common.delete" => "Excluir",
        "common.retry" => "Tentar novamente",
        "common.close" => "Fechar",
        "common.confirm" => "Confirmar",
        "common.load_more" => "Carregar mais",
        "common.sync_now" => "Sincronizar agora",
        _ => return None,
    })
}
