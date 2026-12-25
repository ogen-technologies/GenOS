//! Copyable presentation contains public choices only, never field contents.
use super::*;
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Page {
    pub stage: Stage,
    pub account_page: AccountPage,
    pub purpose: Purpose,
    pub method: Method,
    pub settings: Settings,
}
impl Page {
    pub fn same_route(self, other: Self) -> bool {
        self.stage == other.stage
            && self.account_page == other.account_page
            && self.purpose == other.purpose
    }
}
impl SetupUi {
    pub fn input_context(&self) -> crate::keyboard::Context {
        use crate::keyboard::{Context, InputKind};
        match self.stage {
            Stage::RecoveryInput | Stage::RecoveryConfirm => Context {
                kind: InputKind::Hex,
                sensitive: true,
            },
            Stage::Authenticate | Stage::Credential | Stage::Confirm => Context {
                kind: InputKind::Text,
                sensitive: true,
            },
            Stage::Account if self.account_page == AccountPage::Code => Context {
                kind: InputKind::Digits,
                sensitive: true,
            },
            _ => Context::default(),
        }
    }
    pub fn page(&self) -> Page {
        Page {
            stage: self.stage,
            account_page: self.account_page,
            purpose: self.purpose,
            method: self.method,
            settings: self.settings,
        }
    }
    pub fn primary_enabled(&self) -> bool {
        if self.busy() {
            return false;
        }
        match self.stage {
            Stage::Authenticate | Stage::Credential | Stage::Confirm => {
                self.method.validate(self.input.as_bytes()).is_ok()
            }
            Stage::Recovery => self.recovery.as_bytes().len() == 72,
            Stage::RecoveryConfirm => self.input.as_bytes().len() == 6,
            Stage::RecoveryInput => self.input.as_bytes().len() == 72,
            Stage::Account if self.account_page != AccountPage::Choices => {
                self.cloud_available
                    && if self.account_page == AccountPage::Code {
                        (4..=12).contains(&self.input.as_bytes().len())
                    } else {
                        !self.account_name.as_str().is_empty()
                    }
            }
            _ => true,
        }
    }
    pub fn primary_label(&self) -> &'static str {
        let tr = |fr, en| self.settings.language.choose(fr, en);
        match self.stage {
            Stage::Welcome => tr("Commencer", "Get started"),
            Stage::TimeZone if self.purpose == Purpose::Regional => tr("Enregistrer", "Save"),
            Stage::Credential if self.purpose == Purpose::Unlock => tr("Déverrouiller", "Unlock"),
            Stage::Confirm | Stage::RecoveryConfirm | Stage::EndSession => {
                tr("Confirmer", "Confirm")
            }
            Stage::Recovery => tr("J’ai conservé ma clé", "I saved my key"),
            Stage::Account if self.account_page == AccountPage::Choices => {
                if self.purpose == Purpose::Account {
                    tr("Terminer", "Done")
                } else {
                    tr("Continuer sans compte", "Continue without an account")
                }
            }
            Stage::Account if self.account_page == AccountPage::SignIn => {
                tr("Me connecter", "Sign in")
            }
            Stage::Account if self.account_page == AccountPage::Register => {
                tr("Créer mon adresse", "Create my address")
            }
            _ => tr("Continuer", "Continue"),
        }
    }
}
