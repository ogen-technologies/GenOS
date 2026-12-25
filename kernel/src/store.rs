//! Trusted install workflow. UI gestures emit intents, transport returns bounded
//! bytes, and gen-runtime alone changes the registry after signature and consent.
use crate::{console::Console, platform, service::Presentation, task::Tasks, timer};
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::{
    fmt::Write,
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};
use gen_app_contract::{
    AppError, Resource, Text,
    store::{Catalogue, Intent, Listing, PackageReview},
};
use gen_hal::Platform;
use gen_shell::Shell;
mod endpoint {
    include!(concat!(env!("OUT_DIR"), "/store_config.rs"));
}
type Runtime = gen_runtime::Runtime<platform::Block>;
type Download =
    Pin<Box<dyn Future<Output = Result<gen_network::http::Response, gen_network::Error>>>>;
pub struct Store {
    request_id: u64,
    job: Option<Download>,
    catalogue: Catalogue,
    selected: Option<Listing>,
    package: Option<(Vec<u8>, gen_runtime::InstallReview)>,
}
impl Store {
    pub fn new() -> Self {
        Self {
            request_id: 0,
            job: None,
            catalogue: Catalogue::default(),
            selected: None,
            package: None,
        }
    }
    fn target() -> gen_store::compatibility::Target {
        use gen_store::compatibility::{Architecture, Surface, Target};
        let target = crate::service::execution_target();
        Target {
            architecture: match target.architecture {
                gen_app_contract::ExecutableArchitecture::Aarch64 => Architecture::Aarch64,
                gen_app_contract::ExecutableArchitecture::X86_64 => Architecture::X86_64,
            },
            scene_abi: gen_app_contract::PROJECT_ABI_VERSION,
            surface: if target.surface == gen_app_contract::SURFACE_WINDOWED {
                Surface::Windowed
            } else {
                Surface::Compact
            },
            width: target.width,
            height: target.height,
            inputs: target.inputs,
        }
    }
    fn allowed(shell: &Shell, runtime: &Runtime) -> bool {
        runtime.unlocked() && !shell.policy().locked() && !shell.policy().killed(Resource::Internet)
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn cancel(&mut self) {
        if self.job.is_some() {
            let _ = writeln!(Console, "STORE: cancelled download");
        }
        self.job = None;
        self.selected = None;
        self.package = None;
    }
    fn start(
        &mut self,
        path: String,
        ui: &mut impl Presentation,
        network: &mut crate::service::network::Network,
    ) -> Result<(), AppError> {
        if self.job.is_some() {
            return Err(AppError::Busy);
        }
        if endpoint::ROOT.is_empty() {
            ui.notify("Adresse sécurisée du G-Store non configurée.");
            return Err(AppError::Unsupported);
        }
        let epoch = platform::Active::status()
            .utc_seconds
            .ok_or(AppError::Denied)?;
        let mut seed = zeroize::Zeroizing::new([0; 32]);
        getrandom::fill(seed.as_mut()).map_err(|_| AppError::Authentication)?;
        let connection = network.application_stream(endpoint::IP, endpoint::PORT)?;
        let origin = if endpoint::PORT == 443 {
            format!("https://{}", endpoint::HOST)
        } else {
            format!("https://{}:{}", endpoint::HOST, endpoint::PORT)
        };
        self.job = Some(Box::pin(async move {
            gen_network::fetch_application_on(
                connection,
                gen_network::Request {
                    epoch,
                    root: endpoint::ROOT,
                    host: endpoint::HOST,
                    path: &path,
                },
                gen_network::http::BrowserContext {
                    origin: &origin,
                    application: "ogen-os-store-v1",
                },
                &mut seed,
            )
            .await
        }));
        ui.store_busy(self.request_id, true);
        Ok(())
    }
    #[allow(clippy::too_many_arguments)] // Borrowed supervisor owners, never shared across an await.
    pub fn request(
        &mut self,
        intent: Intent,
        request_id: u64,
        shell: &mut Shell,
        runtime: &mut Runtime,
        ui: &mut impl Presentation,
        tasks: &mut Tasks,
        network: &mut crate::service::network::Network,
    ) {
        self.request_id = request_id;
        let _ = writeln!(Console, "STORE: request={request_id} {intent:?}");
        if !Self::allowed(shell, runtime) {
            self.cancel();
            ui.store_busy(self.request_id, false);
            ui.notify("Déverrouillez l’appareil et autorisez le réseau.");
            return;
        }
        let result = (|| {
            match intent {
                Intent::Refresh => {
                    self.cancel();
                    self.start(Self::target().catalogue_path(None)?, ui, network)?;
                }
                Intent::Next => {
                    let Some(next) = self.catalogue.next else {
                        return Ok(());
                    };
                    self.selected = None;
                    self.package = None;
                    self.start(Self::target().catalogue_path(Some(next))?, ui, network)?;
                }
                Intent::Select(_) => return Err(AppError::Invalid),
                Intent::Download(index) => {
                    if self.job.is_some() {
                        return Err(AppError::Busy);
                    }
                    let selected = self
                        .catalogue
                        .items
                        .get(index)
                        .copied()
                        .flatten()
                        .ok_or(AppError::Invalid)?;
                    if let Some(installed) = shell.applications().get(selected.id) {
                        if installed.publisher != selected.publisher {
                            return Err(AppError::InvalidSignature);
                        }
                        if installed.manifest.version >= selected.version {
                            return Err(AppError::Downgrade);
                        }
                    }
                    self.package = None;
                    self.selected = Some(selected);
                    self.start(
                        format!(
                            "/catalog/artifact?artifact={}",
                            gen_store::hex(&selected.artifact)
                        ),
                        ui,
                        network,
                    )?;
                }
                Intent::ApprovePublisher => {
                    let (bytes, prior) = self.package.as_mut().ok_or(AppError::Invalid)?;
                    runtime.approve_publisher(
                        shell.applications(),
                        gen_runtime::Publisher {
                            fingerprint: prior.publisher,
                            label: Text::new(prior.manifest.name.as_str())?,
                        },
                    )?;
                    *prior = runtime.review(shell.applications(), bytes)?;
                    ui.store_review(self.request_id, review(prior));
                }
                Intent::Install => {
                    let (bytes, approved) = self.package.as_ref().ok_or(AppError::Invalid)?;
                    let id = runtime.install(
                        shell.trusted_applications_mut(),
                        bytes,
                        approved,
                        timer::seconds(),
                    )?;
                    unsafe {
                        tasks.reset();
                    }
                    self.package = None;
                    self.selected = None;
                    ui.store_catalogue(self.request_id, self.catalogue);
                    ui.changed(shell, false);
                    ui.notify("Application installée.");
                    let _ = writeln!(Console, "STORE: installed {id:?}");
                }
            }
            Ok::<(), AppError>(())
        })();
        if let Err(error) = result {
            ui.store_busy(self.request_id, false);
            let _ = writeln!(Console, "STORE REQUEST refused: {error:?}");
            if error == AppError::Storage {
                self.cancel();
                let _ = runtime.lock(shell.trusted_applications_mut(), timer::seconds());
                unsafe {
                    tasks.reset();
                }
                shell.clear_private_session();
                ui.unlock_prompt();
            }
            ui.notify(if error == AppError::Unsupported {
                "Réseau ou G-Store non configuré."
            } else {
                "Opération du G-Store refusée."
            });
        }
    }
    pub fn poll(
        &mut self,
        shell: &Shell,
        runtime: Option<&mut Runtime>,
        ui: &mut impl Presentation,
    ) {
        let Some(runtime) = runtime else {
            self.cancel();
            return;
        };
        if !Self::allowed(shell, runtime) || !ui.store_visible() {
            self.cancel();
            return;
        }
        let Some(job) = self.job.as_mut() else {
            return;
        };
        let Poll::Ready(result) = job.as_mut().poll(&mut Context::from_waker(Waker::noop())) else {
            return;
        };
        self.job = None;
        ui.store_busy(self.request_id, false);
        let result = result
            .map_err(|error| {
                let _ = writeln!(Console, "STORE TRANSPORT refused: {error:?}");
                AppError::Unsupported
            })
            .and_then(|response| {
                if let Some(selected) = self.selected {
                    if response.content != gen_network::http::Content::Package
                        || response.body.len() != selected.bytes as usize
                    {
                        return Err(AppError::Invalid);
                    }
                    let approved = runtime.review(shell.applications(), &response.body)?;
                    if approved.id != selected.id
                        || approved.artifact != selected.artifact
                        || approved.publisher != selected.publisher
                        || approved.manifest.version != selected.version
                    {
                        return Err(AppError::InvalidSignature);
                    }
                    ui.store_review(self.request_id, review(&approved));
                    self.package = Some((response.body, approved));
                    let _ = writeln!(Console, "STORE: package ready for consent");
                } else {
                    if response.content != gen_network::http::Content::Json {
                        return Err(AppError::Invalid);
                    }
                    let catalogue = gen_store::catalogue_for(&response.body, Self::target())?;
                    self.catalogue = catalogue;
                    ui.store_catalogue(self.request_id, catalogue);
                    let _ = writeln!(
                        Console,
                        "STORE: catalogue verified transport / {} entries",
                        catalogue.items.iter().flatten().count()
                    );
                }
                Ok(())
            });
        if let Err(error) = result {
            self.package = None;
            let _ = writeln!(Console, "STORE RESPONSE refused: {error:?}");
            ui.notify("Connexion ou paquet non valide.");
        }
    }
}
fn review(value: &gen_runtime::InstallReview) -> PackageReview {
    PackageReview {
        manifest: value.manifest.clone(),
        publisher: value.publisher,
        trusted: value.trusted,
        update: value.previous_version.is_some(),
    }
}
