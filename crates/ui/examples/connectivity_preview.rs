//! Host-only synthetic UI review: bounded PNG captures, no device or private vault.
use gen_app_contract::{Text, communication::*, telephony as t};
use gen_hal::{KeyCode, connectivity::*};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Renderer, UiState, connectivity::Control, settings::SettingsPage};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn setup(page: SettingsPage) -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(page.screen(), 1);
    (shell, ui)
}
fn status() -> Status {
    Status {
        revision: 1,
        generation: 1,
        authorized: true,
        enabled: true,
        phase: Phase::Idle,
        pending: None,
        last_error: None,
    }
}
fn save(folder: &Path, name: &str, shell: &Shell, ui: &mut UiState) {
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, ui, shell, 5000);
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for pixel in pixels {
        rgb.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
    }
    let script = "import sys,struct,zlib\nw,h=int(sys.argv[2]),int(sys.argv[3]); data=sys.stdin.buffer.read(); assert len(data)==w*h*3\ndef chunk(t,d): return struct.pack('>I',len(d))+t+d+struct.pack('>I',zlib.crc32(t+d)&0xffffffff)\nrows=b''.join(b'\\0'+data[y*w*3:(y+1)*w*3] for y in range(h)); out=b'\\x89PNG\\r\\n\\x1a\\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',w,h,8,2,0,0,0))+chunk(b'IDAT',zlib.compress(rows))+chunk(b'IEND',b'');open(sys.argv[1],'wb').write(out)";
    let mut child = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(folder.join(format!("{name}.png")))
        .arg(gen_ui::WIDTH.to_string())
        .arg(gen_ui::HEIGHT.to_string())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&rgb).unwrap();
    assert!(child.wait().unwrap().success());
}
fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "artifacts/connectivity-ui".to_string());
    let folder = Path::new(&path);
    std::fs::create_dir_all(folder).unwrap();
    let (shell, mut ui) = setup(SettingsPage::Wifi);
    let mut wifi = WifiSnapshot {
        status: status(),
        capabilities: WifiCapabilities {
            present: true,
            wpa2_personal: true,
            wpa3_personal: true,
            ..WifiCapabilities::NONE
        },
        networks: [None; wifi::MAX_NETWORKS],
        profiles: [None; wifi::MAX_PROFILES],
        connected: None,
        truncated: false,
    };
    wifi.networks[0] = Some(WifiNetwork {
        bssid: [2, 1, 2, 3, 4, 5],
        ssid: Some(Ssid::new(b"Maison").unwrap()),
        security: WifiSecurity::Wpa2Personal,
        signal_dbm: -45,
        frequency_mhz: 2412,
    });
    ui.apply_wifi(&wifi, ui.connectivity_epoch());
    ui.activate(Action::Connectivity(Control::Wifi([2, 1, 2, 3, 4, 5])), 2);
    ui.activate(Action::Connectivity(Control::JoinNetwork), 3);
    ui.activate(Action::Connectivity(Control::Focus(1)), 4);
    for (i, c) in "synthetic".chars().enumerate() {
        ui.key(KeyCode::Character(c), 10 + i as u64);
    }
    save(folder, "wifi-password", &shell, &mut ui);
    if let Some(Effect::Connectivity(request)) =
        ui.activate(Action::Connectivity(Control::Submit), 2100)
    {
        let _ = ui.take_connectivity_input(request);
        let operation = Operation {
            id: 33,
            generation: 1,
        };
        ui.connectivity_operation(gen_ui::connectivity::OperationEvent {
            request,
            operation,
            stage: gen_ui::connectivity::Stage::Accepted,
        });
        ui.connectivity_operation(gen_ui::connectivity::OperationEvent {
            request,
            operation,
            stage: gen_ui::connectivity::Stage::Progress(
                gen_ui::connectivity::Progress::WaitingForAddress,
            ),
        });
        save(folder, "wifi-working", &shell, &mut ui);
    }

    let (shell, mut ui) = setup(SettingsPage::Bluetooth);
    ui.activate(Action::Handedness(gen_desktop::Handedness::Left), 1);
    let peer = PeerId(17);
    let mut name = [0; 64];
    name[..7].copy_from_slice(b"Clavier");
    let mut bt = BluetoothSnapshot {
        status: Status {
            phase: Phase::AwaitingConfirmation,
            ..status()
        },
        capabilities: BluetoothCapabilities {
            present: true,
            low_energy: true,
            ..BluetoothCapabilities::NONE
        },
        peers: [None; bluetooth::MAX_PEERS],
        connected: [None; bluetooth::MAX_LINKS],
        pairing: Some(bluetooth::PairingChallenge {
            operation: Operation {
                id: 9,
                generation: 1,
            },
            peer,
            challenge: 22,
            method: PairingMethod::PasskeyEntry,
            expires_at_us: 20000,
            answered: false,
        }),
        truncated: false,
    };
    bt.peers[0] = Some(BluetoothPeer {
        id: peer,
        name,
        name_len: 7,
        signal_dbm: -45,
        bonded: false,
    });
    ui.apply_bluetooth(&bt, ui.connectivity_epoch());
    ui.activate(Action::Connectivity(Control::Bluetooth(peer)), 2);
    ui.activate(Action::Connectivity(Control::EnterPasskey(peer)), 3);
    save(folder, "bluetooth-left", &shell, &mut ui);
    let (shell, mut ui) = setup(SettingsPage::Usb);
    save(folder, "usb-unavailable", &shell, &mut ui);
    let (shell, mut ui) = setup(SettingsPage::Cellular);
    let id = t::SubscriptionId::from_raw(1).unwrap();
    let mut sim = t::Snapshot {
        allowed: true,
        first_unlock_done: true,
        locked: false,
        ..t::Snapshot::EMPTY
    };
    sim.subscriptions[0] = Some(t::Subscription {
        id,
        kind: t::SimKind::Physical { slot: 0 },
        sim: t::SimState::PinRequired,
        pin_remaining: Some(2),
        puk_remaining: Some(10),
        registration: t::Registration::Offline,
        radio_enabled: true,
        capabilities: t::Capabilities {
            voice: true,
            sms: true,
            ..Default::default()
        },
    });
    ui.apply_telephony(&sim, ui.connectivity_epoch());
    ui.activate(Action::Connectivity(Control::Subscription(id)), 2);
    ui.activate(Action::Connectivity(Control::UnlockSim(id)), 3);
    ui.activate(Action::Connectivity(Control::Focus(1)), 4);
    ui.key(KeyCode::Character('1'), 5);
    ui.key(KeyCode::Character('2'), 6);
    save(folder, "sim-pin", &shell, &mut ui);
    {
        use gen_app_contract::connectivity::esim as e;
        use gen_ui::connectivity::EsimControl as E;
        let (shell, mut ui) = setup(SettingsPage::Cellular);
        let mut snapshot = e::Snapshot {
            generation: 1,
            revision: 1,
            allowed: true,
            ..Default::default()
        };
        snapshot.cards[0] = Some(e::Card {
            id: 1,
            slot: 0,
            port: 0,
            can_install: true,
            can_manage: true,
        });
        snapshot.routes[0] = Some(e::Route {
            identity: e::NetworkRoute {
                id: 1,
                generation: 1,
                revision: 1,
            },
            label: Text::literal("Wi-Fi de démonstration"),
        });
        ui.apply_esim(snapshot.clone(), ui.connectivity_epoch());
        ui.activate(Action::Connectivity(Control::Esim(E::Card(1))), 2);
        save(folder, "esim-empty", &shell, &mut ui);
        ui.activate(Action::Connectivity(Control::Esim(E::Install(1))), 3);
        save(folder, "esim-network", &shell, &mut ui);
        snapshot.revision = 2;
        snapshot.pending = Some(e::Pending {
            operation: 1,
            revision: 1,
            euicc: 1,
            phase: e::Phase::AwaitConsent,
            can_cancel: true,
            can_recover: false,
        });
        snapshot.offer = Some(e::Offer {
            operator: Text::literal("Opérateur exemple"),
            profile: Text::literal("Forfait personnel"),
            confirmation_required: true,
        });
        ui.apply_esim(snapshot.clone(), ui.connectivity_epoch());
        ui.activate(Action::Connectivity(Control::Esim(E::Operation(1))), 4);
        save(folder, "esim-offer", &shell, &mut ui);
        ui.activate(Action::Connectivity(Control::Focus(2)), 5);
        ui.key(KeyCode::Character('2'), 6);
        save(folder, "esim-confirmation", &shell, &mut ui);
        snapshot.revision = 3;
        snapshot.offer = None;
        let pending = snapshot.pending.as_mut().unwrap();
        pending.phase = e::Phase::Unknown;
        pending.can_cancel = false;
        pending.can_recover = true;
        ui.apply_esim(snapshot, ui.connectivity_epoch());
        save(folder, "esim-unknown", &shell, &mut ui);
    }
    let (shell, mut ui) = setup(SettingsPage::Connections);
    ui.navigate(gen_ui::Screen::Home, 1);
    let Some(Effect::Communication(r)) = ui.activate(Action::Communication(Tab::Messages), 2)
    else {
        panic!("history")
    };
    let mut projection = Projection::EMPTY;
    projection.available = true;
    let mut page = HistoryPage::empty(HistoryFilter::Messages);
    page.revision = 1;
    for (i, state) in [
        HistoryState::Received,
        HistoryState::Submitted,
        HistoryState::Unknown,
    ]
    .into_iter()
    .enumerate()
    {
        page.entries[i] = Some(HistoryEntry {
            id: HistoryId {
                scope: [1; 32],
                value: i as u64 + 1,
            },
            kind: if i == 0 {
                HistoryKind::IncomingSms
            } else {
                HistoryKind::OutgoingSms
            },
            state,
            timestamp_kind: gen_app_contract::communication::TimestampKind::Unknown,
            at: 10,
            subscription: 1,
            number: Text::literal(["0612345678", "0612345679", "0612345680"][i]),
            text: Text::literal("Aperçu de message de démonstration"),
            partial: false,
            continuation: None,
        });
    }
    projection.history = Some(page);
    assert!(ui.complete_communication(r.generation, projection));
    save(folder, "history", &shell, &mut ui);
    let Some(Effect::Communication(r)) = ui.activate(
        Action::CommunicationRoute(Route::Conversation { anchor: 1 }),
        2100,
    ) else {
        panic!("conversation")
    };
    let mut projection = Projection::EMPTY;
    projection.available = true;
    let anchor = HistoryId {
        scope: [1; 32],
        value: 1,
    };
    let mut page = HistoryPage::empty(HistoryFilter::Messages);
    page.conversation = Some(anchor);
    page.revision = 2;
    for i in 0..2 {
        page.entries[i] = Some(HistoryEntry {
            id: anchor,
            kind: HistoryKind::IncomingSms,
            state: HistoryState::Received,
            at: 1_800_000_000,
            timestamp_kind: TimestampKind::Utc,
            subscription: 1,
            number: Text::literal("+33 6 00 00 00 00"),
            text: Text::literal(
                "Message de démonstration conservé sur plusieurs lignes.\n\nLe texte se replie selon la largeur disponible ; la pagination garde l’identité du message et sa ligne.",
            ),
            partial: false,
            continuation: Some(Continuation {
                part: i as u8,
                total: 2,
            }),
        });
    }
    projection.history = Some(page);
    assert!(ui.complete_communication(r.generation, projection));
    save(folder, "conversation", &shell, &mut ui);
    let (shell, mut ui) = setup(SettingsPage::Connections);
    ui.navigate(gen_ui::Screen::Home, 1);
    let Some(Effect::Communication(r)) = ui.open_notification_target(
        gen_app_contract::notifications::Target::Conversation {
            subscription: 2,
            conversation: 42,
        },
        2,
    ) else {
        panic!("MMS notification")
    };
    let id = HistoryId {
        scope: [2; 32],
        value: 42,
    };
    let mut projection = Projection::EMPTY;
    projection.available = true;
    let mut page = HistoryPage::empty(HistoryFilter::Messages);
    page.detail = true;
    page.revision = 1;
    page.entries[0] = Some(HistoryEntry {
        id,
        kind: HistoryKind::IncomingMms,
        state: HistoryState::Received,
        at: 1805310000,
        timestamp_kind: TimestampKind::Utc,
        subscription: 2,
        number: Text::literal("+33 6 00 00 00 00"),
        text: Text::literal("Quelques nouvelles"),
        partial: false,
        continuation: None,
    });
    projection.history = Some(page);
    let mut detail = MmsDetail {
        id,
        revision: 3,
        state: HistoryState::Received,
        subject: Text::literal("Quelques nouvelles"),
        parts: [const { None }; PARTS],
        can_retrieve: false,
        network: Text::EMPTY,
        preview: None,
    };
    detail.parts[0] = Some(MmsPart {
        index: 0,
        name: Text::literal("Message.txt"),
        media_type: Text::literal("text/plain"),
        bytes: 810,
        text_preview: true,
    });
    detail.parts[1] = Some(MmsPart {
        index: 1,
        name: Text::literal("Photo.jpg"),
        media_type: Text::literal("image/jpeg"),
        bytes: 12500,
        text_preview: false,
    });
    projection.mms = Some(detail);
    assert!(ui.complete_communication(r.generation, projection.clone()));
    save(folder, "mms-attachments", &shell, &mut ui);
    let Some(Effect::Communication(r)) = ui.activate(
        Action::CommunicationMms(MmsCommand::ReadPart {
            id,
            revision: 3,
            part: 0,
            offset: 0,
        }),
        3000,
    ) else {
        panic!("MMS part")
    };
    projection.mms.as_mut().unwrap().preview = Some(MmsPreview {
        part: 0,
        offset: 0,
        next: Some(512),
        text: Text::literal(
            "Bonjour !\n\nVoici les nouvelles de la semaine. Ce texte de démonstration est lu depuis une plage authentifiée du message.\n\nLa page suivante conserve l’identité de la pièce et sa révision.",
        ),
        error: None,
    });
    assert!(ui.complete_communication(r.generation, projection));
    save(folder, "mms-text", &shell, &mut ui);
}
