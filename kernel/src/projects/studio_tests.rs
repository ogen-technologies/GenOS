//! Invoked only from the existing sentinelled QEMU vault fixture. The actual
//! Runtime, policy, signing key, package verifier and installer are exercised.
use super::*;
use crate::{console::Console, projects::Projects, timer};
use core::fmt::Write;
use gen_app_contract::{Mode, Rule};
use gen_studio_app::{Intent, Status};

struct Driver<'a> {
    tool: Studio,
    io: Io,
    runtime: &'a mut Runtime,
    shell: &'a mut Shell,
}
impl Driver<'_> {
    fn event(&mut self, event: AppEvent) -> Arc<SceneSet> {
        self.tool
            .event(
                event,
                self.runtime,
                self.shell,
                &mut self.io,
                timer::milliseconds(),
            )
            .expect("Studio fixture event")
    }
    fn intent(&mut self, intent: Intent) {
        let effects = self.tool.editor.as_mut().unwrap().intent(intent).unwrap();
        self.tool
            .handle_effects(
                effects,
                self.runtime,
                self.shell,
                &mut self.io,
                timer::milliseconds(),
            )
            .expect("Studio fixture effect");
    }
    fn project(&self) -> &Project {
        self.tool.editor.as_ref().unwrap().workspace().project()
    }
    fn authoring(
        &mut self,
        operation: gen_app_contract::authoring::ports::Operation,
        artifact: Option<[u8; 32]>,
    ) -> gen_app_contract::authoring::ports::ResultEvent {
        use gen_app_contract::authoring::ports::{ProjectRevision, Request};
        let source = self.project();
        let canonical = Zeroizing::new(gen_studio::codec::encode(source).unwrap());
        let project = ProjectRevision {
            project: source.id,
            revision: source.revision,
            source_digest: gen_crypto::digest(&canonical),
        };
        self.tool
            .assistant_authoring(
                Request {
                    project,
                    operation,
                    artifact,
                },
                EditContext {
                    runtime: self.runtime,
                    shell: self.shell,
                    io: &mut self.io,
                    now: timer::milliseconds(),
                },
            )
            .unwrap()
            .1
    }
    fn install(&mut self, assisted_build: bool) -> AppId {
        use gen_app_contract::authoring::ports::{Operation as Requested, ResultEvent};
        let architecture = self.runtime.execution_target().architecture;
        let build_receipt = if assisted_build {
            Some(self.authoring(Requested::Build(architecture), None))
        } else {
            self.intent(Intent::Operation(Operation::Build));
            None
        };
        assert_eq!(self.tool.editor.as_ref().unwrap().status(), Status::Built);
        let bytes = &self.tool.built.as_ref().unwrap().bytes;
        let parts = gen_package::PackageParts::parse(bytes).unwrap();
        assert_eq!(parts.manifest.abi, gen_app_contract::PROJECT_ABI_VERSION);
        let program = gen_studio::Program::decode(parts.program.unwrap()).unwrap();
        assert_eq!(program.project(), self.project());
        if let Some(ResultEvent::Built {
            architecture: actual,
            manifest_digest,
            artifact,
            ..
        }) = build_receipt
        {
            assert_eq!(actual, architecture);
            assert_eq!(manifest_digest, gen_crypto::digest(parts.encoded));
            assert_eq!(artifact, self.tool.built.as_ref().unwrap().artifact.digest);
        } else {
            assert!(build_receipt.is_none());
        }
        if assisted_build {
            self.intent(Intent::Operation(Operation::ReviewInstall));
        } else {
            let digest = self.tool.built.as_ref().unwrap().artifact.digest;
            assert!(
                matches!(self.authoring(Requested::Review,Some(digest)),ResultEvent::Reviewed{artifact,..}if artifact==digest)
            );
        }
        let lease = self.tool.reviewed.as_ref().unwrap();
        let application = lease.review.id;
        let publisher = lease.review.publisher;
        let trusted = lease.review.trusted;
        assert_eq!(self.runtime.publisher_trusted(publisher), trusted);
        // Admission to the review does not grant publisher trust or install.
        assert!(
            self.tool
                .editor
                .as_mut()
                .unwrap()
                .intent(Intent::Operation(Operation::Install))
                .is_err()
        );
        let mut final_action = false;
        for _ in 0..16 {
            let scene = self.tool.publication().unwrap();
            if scene.nodes().any(|node| node.id == 37) {
                let expected = if trusted {
                    "Installer cette version"
                } else {
                    "Autoriser cet éditeur et installer"
                };
                assert!(scene.nodes().any(|node| node.text.as_str() == expected));
                final_action = true;
                break;
            }
            self.event(AppEvent::Activate(31));
        }
        assert!(final_action, "last native review page unavailable");
        self.event(AppEvent::Activate(37));
        assert_eq!(
            self.tool.editor.as_ref().unwrap().status(),
            Status::Installed
        );
        assert!(self.tool.reviewed.is_none());
        assert_eq!(
            self.shell
                .applications()
                .get(application)
                .unwrap()
                .manifest
                .version,
            self.project().version
        );
        assert!(self.runtime.publisher_trusted(publisher));
        application
    }
}
fn passed(name: &str) {
    let _ = writeln!(Console, "STUDIO_TEST {name}: PASS");
}

/// This does not format, reinitialize or replace the fixture's block owner.
/// Existing applications and source projects are preserved.
pub(crate) fn run(runtime: &mut Runtime, shell: &mut Shell) {
    assert!(runtime.unlocked() && !shell.policy().locked());
    let previous = shell
        .applications()
        .records()
        .find(|record| record.subject == shell.policy().foreground())
        .map(|record| record.id);
    shell
        .trusted_applications_mut()
        .admit_studio(timer::seconds())
        .unwrap();
    let instance = shell
        .trusted_applications_mut()
        .launch(AppId::Studio, timer::seconds())
        .unwrap();
    let existing = runtime.projects().unwrap().len();
    let viewport = ViewportMetrics {
        revision: 1,
        ..ViewportMetrics::legacy()
    };
    let tool = Studio::new(
        runtime,
        instance,
        service::epoch(),
        viewport,
        timer::milliseconds(),
    )
    .unwrap();
    let mut driver = Driver {
        tool,
        io: Io::new(),
        runtime,
        shell,
    };
    driver.event(AppEvent::Activate(1));
    driver.event(AppEvent::TextChanged(
        800,
        Text::literal("Studio QEMU fixture"),
    ));
    driver.event(AppEvent::Activate(2));
    let id = driver.project().id;
    assert_eq!(driver.runtime.projects().unwrap().len(), existing + 1);
    let first = driver.tool.publication().unwrap();
    let second = driver.tool.publication().unwrap();
    let third = driver.tool.publication().unwrap();
    assert!(matches!(
        driver.tool.event(
            AppEvent::ViewportChanged(viewport),
            driver.runtime,
            driver.shell,
            &mut driver.io,
            timer::milliseconds()
        ),
        Err(AppError::Busy)
    ));
    assert!(driver.tool.publication_pending());
    assert_eq!(driver.tool.delay_ms(timer::milliseconds()), None);
    drop(first);
    let recovered = driver
        .tool
        .poll(
            driver.runtime,
            driver.shell,
            &mut driver.io,
            timer::milliseconds(),
        )
        .unwrap()
        .expect("latest pose after reader release");
    assert!(!driver.tool.publication_pending());
    assert_eq!(recovered.first().viewport, Some(viewport));
    drop((second, third, recovered));
    passed("publication-reader-fence-coalesces-without-idle-poll");
    driver.event(AppEvent::Activate(1)); // Enter native edit mode.
    let revision = driver.project().revision;
    let edited_at = timer::milliseconds().saturating_sub(AUTOSAVE_MS + 1);
    driver
        .tool
        .apply_commands(
            id,
            revision,
            &[
                Command::Rename(Text::literal("Source privée sauvegardée")),
                Command::SetConnection(gen_studio::Connection {
                    id: gen_studio::Id(4),
                    provider: gen_studio::Id(3),
                    name: Text::literal("Connexion protégée"),
                    transport: gen_studio::Transport::Http,
                    host: Text::literal("service.example.test"),
                    port: 443,
                    tls: true,
                    allow_cleartext: false,
                    authentication: gen_studio::Authentication::Bearer(7),
                }),
            ],
            EditContext {
                runtime: driver.runtime,
                shell: driver.shell,
                io: &mut driver.io,
                now: edited_at,
            },
        )
        .unwrap();
    assert_eq!(
        driver.runtime.load_project(id).unwrap().name.as_str(),
        "Studio QEMU fixture"
    );
    assert!(
        driver
            .tool
            .poll(
                driver.runtime,
                driver.shell,
                &mut driver.io,
                edited_at + AUTOSAVE_MS - 1
            )
            .unwrap()
            .is_none()
    );
    assert!(
        driver
            .tool
            .poll(
                driver.runtime,
                driver.shell,
                &mut driver.io,
                edited_at + AUTOSAVE_MS
            )
            .unwrap()
            .is_some()
    );
    assert_eq!(driver.runtime.load_project(id).unwrap(), *driver.project());
    assert!(driver.tool.autosave.is_none());
    passed("browser-create-edit-deferred-save");

    // Returning to the browser drops the old workspace; reopening reads the
    // encrypted Runtime source through the actual production open path.
    assert!(
        driver
            .event(AppEvent::Back)
            .nodes()
            .any(|node| { node.text.as_str() == "Vos projets" }),
        "returning from the editor must present the project list, not its old creation form"
    );
    assert!(driver.tool.editor.is_none());
    let at = driver
        .runtime
        .projects()
        .unwrap()
        .iter()
        .position(|p| p.id == id)
        .unwrap();
    for _ in 0..at / 8 {
        driver.event(AppEvent::Activate(31));
    }
    driver.event(AppEvent::Activate(100 + (at % 8) as u16));
    assert_eq!(driver.project().name.as_str(), "Source privée sauvegardée");
    driver.event(AppEvent::Activate(1));
    passed("browser-reopens-committed-source");

    use gen_app_contract::authoring::ports::{Operation as Requested, ProjectRevision, Request};
    let source = driver.project();
    let canonical = Zeroizing::new(gen_studio::codec::encode(source).unwrap());
    let project = ProjectRevision {
        project: source.id,
        revision: source.revision,
        source_digest: gen_crypto::digest(&canonical),
    };
    let unsupported = match driver.runtime.execution_target().architecture {
        gen_app_contract::ExecutableArchitecture::Aarch64 => {
            gen_app_contract::ExecutableArchitecture::X86_64
        }
        gen_app_contract::ExecutableArchitecture::X86_64 => {
            gen_app_contract::ExecutableArchitecture::Aarch64
        }
    };
    for (request, error) in [
        (
            Request {
                project: ProjectRevision {
                    source_digest: [0x7a; 32],
                    ..project
                },
                operation: Requested::Validate,
                artifact: None,
            },
            AppError::StaleInstance,
        ),
        (
            Request {
                project,
                operation: Requested::Build(unsupported),
                artifact: None,
            },
            AppError::Unsupported,
        ),
        (
            Request {
                project,
                operation: Requested::Reconcile,
                artifact: Some([1; 32]),
            },
            AppError::Unsupported,
        ),
    ] {
        assert!(
            matches!(driver.tool.assistant_authoring(request,EditContext{
            runtime:driver.runtime,shell:driver.shell,io:&mut driver.io,now:timer::milliseconds()
        }),Err(actual)if actual==error)
        );
        assert!(driver.tool.editor.as_ref().unwrap().pending().is_none());
    }
    assert!(matches!(
        driver.authoring(
            gen_app_contract::authoring::ports::Operation::Validate,
            None
        ),
        gen_app_contract::authoring::ports::ResultEvent::Validated(_)
    ));
    let application = driver.install(false);
    let previous_bytes = Zeroizing::new(driver.tool.built.as_ref().unwrap().bytes.to_vec());
    assert_eq!(
        driver
            .runtime
            .review(driver.shell.applications(), &previous_bytes),
        Err(AppError::Downgrade)
    );
    passed("real-package-exact-review-explicit-install");
    driver.intent(Intent::NextVersion);
    assert_eq!(driver.project().version, 2);
    assert!(driver.tool.built.is_none() && driver.tool.reviewed.is_none());
    assert_eq!(driver.install(true), application);
    assert_eq!(
        driver
            .runtime
            .review(driver.shell.applications(), &previous_bytes),
        Err(AppError::Downgrade)
    );
    passed("explicit-version-real-update-no-replay");

    // Settings inspects the verified installed Program and prepares only a
    // bounded Background principal, never an application window or foreground.
    use gen_app_contract::project_connections as connections;
    let mut owners = Projects::new();
    let artifact = driver
        .shell
        .applications()
        .get(application)
        .unwrap()
        .artifact;
    let list = connections::Request {
        id: 1,
        epoch: 0,
        application,
        artifact,
        command: connections::Command::List { page: 0 },
    };
    let listed = owners
        .list_connections(list, driver.runtime, driver.shell)
        .unwrap();
    assert_eq!(listed.version, 2);
    assert_eq!(listed.items[0].as_ref().unwrap().connection, 4);
    assert_eq!(
        listed.items[0].as_ref().unwrap().credential,
        Some(gen_app_contract::project_credentials::Kind::Bearer)
    );
    let foreground = driver.shell.policy().foreground();
    let selected = driver.shell.app();
    let configure = connections::Request {
        id: 2,
        epoch: service::epoch(),
        command: connections::Command::Configure { connection: 4 },
        ..list
    };
    let authorization = owners
        .prepare_installed_credential(configure, driver.runtime, driver.shell, 1, timer::seconds())
        .unwrap();
    assert!(owners.credential_current(&authorization, driver.runtime, driver.shell));
    assert_eq!(
        driver
            .shell
            .applications()
            .get(application)
            .unwrap()
            .lifecycle,
        gen_apps::Lifecycle::Background
    );
    assert_eq!(driver.shell.policy().foreground(), foreground);
    assert_eq!(driver.shell.app(), selected);
    assert!(owners.sessions.is_empty());
    let project = owners.credential_project(&authorization).unwrap();
    assert_eq!(project.version, 2);
    driver
        .runtime
        .save_project_credential(
            driver.shell.applications(),
            &authorization,
            project,
            service::epoch(),
            b"",
            b"disposable-fixture-token",
        )
        .unwrap();
    assert_eq!(
        driver.runtime.save_project_credential(
            driver.shell.applications(),
            &authorization,
            project,
            service::epoch(),
            b"",
            b"must-not-overwrite"
        ),
        Err(AppError::Busy)
    );
    match driver
        .runtime
        .resolve_project_credential(
            driver.shell.applications(),
            authorization.request().scope,
            &project.connections[0],
            service::epoch(),
        )
        .unwrap()
    {
        gen_runtime::project_credentials::Resolved::Bearer { token, .. } => {
            assert_eq!(token.as_str(), "disposable-fixture-token")
        }
        _ => panic!("wrong protected credential kind"),
    }
    owners.finish_credential_context(&authorization, driver.shell, timer::seconds());
    assert!(!owners.credential_current(&authorization, driver.runtime, driver.shell));
    assert_eq!(
        driver
            .shell
            .applications()
            .get(application)
            .unwrap()
            .lifecycle,
        gen_apps::Lifecycle::Stopped
    );
    assert!(matches!(
        owners.prepare_installed_credential(
            configure,
            driver.runtime,
            driver.shell,
            2,
            timer::seconds()
        ),
        Err(AppError::StaleInstance)
    ));
    assert!(matches!(
        owners.list_connections(
            connections::Request {
                id: 3,
                artifact: [0x19; 32],
                ..list
            },
            driver.runtime,
            driver.shell
        ),
        Err(AppError::StaleInstance)
    ));
    passed("installed-settings-background-exact-prompt-no-replay");

    // The assistant path returns a receipt only after the same real save CAS.
    driver.intent(Intent::ToggleEdit);
    assert_eq!(
        driver.tool.editor.as_ref().unwrap().mode(),
        gen_studio_app::Mode::Inspect
    );
    let old_revision = driver.project().revision;
    let held = [
        driver.tool.publication().unwrap(),
        driver.tool.publication().unwrap(),
        driver.tool.publication().unwrap(),
    ];
    let (scene, receipt) = driver
        .tool
        .apply_commands_saved(
            id,
            old_revision,
            &[
                Command::Rename(Text::literal("Reçu local confirmé")),
                Command::AddPage {
                    page: gen_studio::Page {
                        id: gen_studio::Id(10),
                        title: Text::literal("Deuxième page"),
                        root: gen_studio::Id(11),
                    },
                    root: gen_studio::Node {
                        id: gen_studio::Id(11),
                        parent: None,
                        placement: gen_studio::Placement::Root,
                        component: gen_studio::Component::Container(gen_studio::Layout::Flow {
                            axis: gen_studio::Axis::Column,
                            gap: 8,
                            padding: 12,
                        }),
                        label: Text::literal("Nouvelle page"),
                        properties: Vec::new(),
                        action: None,
                    },
                },
            ],
            EditContext {
                runtime: driver.runtime,
                shell: driver.shell,
                io: &mut driver.io,
                now: timer::milliseconds(),
            },
        )
        .unwrap();
    assert!(scene.is_none());
    assert!(driver.tool.publication_pending());
    drop(held);
    assert!(
        driver
            .tool
            .poll(
                driver.runtime,
                driver.shell,
                &mut driver.io,
                timer::milliseconds()
            )
            .unwrap()
            .is_some()
    );
    assert_eq!(receipt.id, id);
    assert_eq!(receipt.revision, old_revision + 1);
    assert_eq!(
        driver.runtime.load_project(id).unwrap().revision,
        receipt.revision
    );
    assert_eq!(driver.tool.saved_revision, Some(receipt.revision));
    assert!(driver.tool.autosave.is_none());
    assert_eq!(
        driver.tool.editor.as_ref().unwrap().mode(),
        gen_studio_app::Mode::Edit
    );
    assert!(matches!(
        driver.tool.apply_commands_saved(
            id,
            old_revision,
            &[Command::Rename(Text::literal("Stale must not commit"))],
            EditContext {
                runtime: driver.runtime,
                shell: driver.shell,
                io: &mut driver.io,
                now: timer::milliseconds(),
            },
        ),
        Err(AppError::StaleInstance)
    ));
    assert_eq!(
        driver.runtime.load_project(id).unwrap().name.as_str(),
        "Reçu local confirmé"
    );
    let navigation = ProjectRevision {
        project: id,
        revision: receipt.revision,
        source_digest: receipt.digest,
    };
    assert!(
        driver
            .tool
            .assistant_navigate(
                navigation,
                gen_studio::Id(10),
                EditContext {
                    runtime: driver.runtime,
                    shell: driver.shell,
                    io: &mut driver.io,
                    now: timer::milliseconds()
                }
            )
            .unwrap()
            .is_some()
    );
    assert_eq!(
        driver.tool.editor.as_ref().unwrap().page(),
        gen_studio::Id(10)
    );
    assert_eq!(driver.project().revision, receipt.revision);
    assert_eq!(
        driver.runtime.load_project(id).unwrap().revision,
        receipt.revision
    );
    assert!(matches!(
        driver.tool.assistant_navigate(
            navigation,
            gen_studio::Id(999),
            EditContext {
                runtime: driver.runtime,
                shell: driver.shell,
                io: &mut driver.io,
                now: timer::milliseconds()
            }
        ),
        Err(AppError::NotFound)
    ));
    driver
        .tool
        .handle_effects(
            core::iter::once(Effect::ConfigureCredential {
                connection: gen_studio::Id(4),
                slot: 7,
                kind: gen_studio_app::CredentialKind::Bearer,
            }),
            driver.runtime,
            driver.shell,
            &mut driver.io,
            timer::milliseconds(),
        )
        .unwrap();
    let credential = driver
        .tool
        .take_credential_request()
        .expect("protected OS metadata");
    assert_eq!(credential.instance, instance);
    assert_eq!(credential.epoch, service::epoch());
    assert_eq!(Some(credential.scope), driver.runtime.data_scope());
    assert_eq!(credential.project, navigation);
    assert_eq!(credential.connection, gen_studio::Id(4));
    assert_eq!(credential.slot, 7);
    assert!(driver.tool.take_credential_request().is_none());
    assert_eq!(
        driver.tool.prepare_credential(
            gen_studio::Id(4),
            7,
            gen_studio_app::CredentialKind::Basic,
            driver.runtime,
            driver.shell
        ),
        Err(AppError::Denied)
    );
    driver
        .tool
        .flush_on_close(driver.runtime, driver.shell)
        .unwrap();
    passed("assistant-receipt-after-real-save-stale-refused");

    driver.intent(Intent::Preview);
    assert!(driver.tool.preview_scope().is_none());
    let preview_revision = driver.project().revision;
    assert!(matches!(
        driver.tool.apply_commands_saved(
            id,
            preview_revision,
            &[Command::Rename(Text::literal("Must not edit a preview"))],
            EditContext {
                runtime: driver.runtime,
                shell: driver.shell,
                io: &mut driver.io,
                now: timer::milliseconds()
            }
        ),
        Err(AppError::Denied)
    ));
    driver.intent(Intent::TogglePreviewOnline);
    assert!(driver.tool.preview_scope().is_none());
    assert_eq!(
        driver.tool.editor.as_ref().unwrap().preview_access(),
        gen_studio_app::PreviewAccess::Offline
    );
    let rule = driver
        .shell
        .policy()
        .rule(instance.subject, Resource::Internet);
    driver
        .runtime
        .set_permission(
            driver.shell.trusted_applications_mut(),
            AppId::Studio,
            Resource::Internet,
            Rule::new(Mode::Always, None),
            timer::seconds(),
        )
        .unwrap();
    driver.intent(Intent::TogglePreviewOnline);
    let scope = driver
        .tool
        .preview_scope()
        .expect("explicit real policy admission");
    assert_eq!(scope.application, AppId::Studio);
    assert_eq!(scope.instance, instance);
    assert_eq!(
        (scope.project, scope.revision),
        (id, driver.project().revision)
    );
    driver.intent(Intent::LeavePreview);
    assert!(driver.tool.preview_scope().is_none());
    assert_eq!(driver.io.pending(), 0);
    assert!(!driver.tool.completion(
        Completion {
            scope,
            ticket: IoTicket {
                session: scope.session,
                epoch: scope.epoch,
                operation: 1
            },
            result: Ok(gen_studio::Value::Text("retired response".into())),
        },
        timer::milliseconds(),
    ));
    driver
        .runtime
        .set_permission(
            driver.shell.trusted_applications_mut(),
            AppId::Studio,
            Resource::Internet,
            rule,
            timer::seconds(),
        )
        .unwrap();
    passed("offline-default-own-scope-revoked-on-exit");

    // Remove only this helper's new installation/source; the original fixture
    // applications remain available to the vault-loss assertions that follow.
    driver
        .runtime
        .uninstall_project(
            driver.shell.trusted_applications_mut(),
            application,
            true,
            timer::seconds(),
        )
        .unwrap();
    driver.event(AppEvent::Back);
    let at = driver
        .runtime
        .projects()
        .unwrap()
        .iter()
        .position(|p| p.id == id)
        .unwrap();
    for _ in 0..at / 8 {
        driver.event(AppEvent::Activate(31));
    }
    driver.event(AppEvent::Activate(200 + (at % 8) as u16));
    assert_eq!(driver.runtime.projects().unwrap().len(), existing + 1);
    driver.event(AppEvent::Activate(4));
    assert_eq!(driver.runtime.projects().unwrap().len(), existing);
    driver.tool.retire(&mut driver.io);
    driver
        .shell
        .trusted_applications_mut()
        .stop(instance, false, timer::seconds())
        .unwrap();
    if let Some(previous) = previous {
        driver
            .shell
            .trusted_applications_mut()
            .resume(previous, timer::seconds())
            .unwrap();
    }
    passed("confirmed-delete-preserves-existing-fixture");
}
