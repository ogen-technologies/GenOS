//! Borrowed native scene projection; no document mutation or service calls.
use super::*;
impl Editor {
    pub(crate) fn draw_data(&self, view: &mut View<'_>) -> Result<()> {
        let mut r = self.work_rect();
        if r.w > 720 {
            r.x += (r.w - 720) / 2;
            r.w = 720;
        }
        view.text(
            B::new(r.x, r.y, r.w - if self.data.draft.as_ref().is_some_and(|draft|matches!(draft,Draft::Memory(memory)if matches!(memory.initial,Value::Array(_)|Value::Object(_)))) {148}else{96}, 40),
            self.data.section.label(),
            T::Section,
        );
        view.action(
            4000,
            B::new(r.x + r.w - 92, r.y, 44, 44),
            Symbol::Compass,
            Tone::Quiet,
            "Choisir le type de données",
        );
        let y = r.y + 48;
        if self.data.picking {
            for (index, section) in Section::ALL
                .iter()
                .skip(self.data.offset)
                .take(self.data_rows())
                .enumerate()
            {
                view.row(
                    4020 + self.data.offset as u16 + index as u16,
                    B::new(r.x, y + index as u16 * 60, r.w, 44),
                    Symbol::Note,
                    section.label(),
                );
            }
            self.draw_data_pager(view, 5, self.data.offset);
            return Ok(());
        }
        if self.data.section == Section::Bindings {
            if self.selected.is_none() {
                view.text(
                    B::new(r.x, y, r.w, 64),
                    "Sélectionnez un élément du canevas avant de le relier à une mémoire.",
                    T::Muted,
                );
                return Ok(());
            }
            let mut label = labels::Label::new();
            label.format(format_args!("Propriété : {:?}", self.data.property));
            view.row(4232, B::new(r.x, y, r.w, 44), Symbol::Note, label.text());
            let mut value = labels::Label::new();
            if let Some(memory) = self
                .workspace
                .project()
                .memories
                .iter()
                .find(|m| Some(m.id) == self.data.memory)
            {
                value.format(format_args!("Mémoire : {}", memory.name.as_str()));
            } else {
                value.format(format_args!("Choisir une mémoire"));
            }
            if self.data_rows() > 1 {
                view.row(
                    4233,
                    B::new(r.x, y + 60, r.w, 44),
                    Symbol::Note,
                    value.text(),
                );
            } else {
                view.row(
                    4233,
                    B::new(r.x, self.layout.previous.y, r.w - 56, 44),
                    Symbol::Note,
                    value.text(),
                );
            }
            if self.mode == Mode::Edit && self.data.memory.is_some() {
                view.action(
                    4008,
                    B::new(r.x + r.w - 44, self.layout.previous.y, 44, 44),
                    Symbol::Check,
                    Tone::Accent,
                    "Lier à cette mémoire",
                );
            }
            return Ok(());
        }
        if let Some(draft) = &self.data.draft {
            if let Draft::Connection(connection) = draft
                && self.mode == Mode::Edit
                && credential_supported(connection)
                && self.data.revision == self.workspace.project().revision
                && self
                    .workspace
                    .project()
                    .connections
                    .iter()
                    .any(|saved| saved == connection)
            {
                view.action(
                    4009,
                    B::new(r.x + r.w - 44, r.y, 44, 44),
                    Symbol::Lock,
                    Tone::Accent,
                    "Configurer l’identifiant privé de ce projet",
                );
            }
            let list = fields(draft);
            for (index, field) in list
                .iter()
                .skip(self.data.fields)
                .take(self.data_rows())
                .enumerate()
            {
                let top = y + index as u16 * 60;
                view.text(B::new(r.x, top, r.w, 16), field_label(*field), T::Caption);
                let mut value = labels::Label::new();
                let editable = self.data_value(draft, *field, &mut value)?;
                if self.mode == Mode::Edit && editable {
                    view.input(
                        4100 + *field as u16,
                        B::new(r.x, top + 16, r.w, 44),
                        value.text(),
                    );
                } else if *field == Field::ItemType {
                    if self.mode == Mode::Edit && self.data_choice(draft, *field) {
                        view.row(
                            4200 + *field as u16,
                            B::new(r.x, top + 16, r.w - 104, 44),
                            Symbol::Arrow,
                            value.text(),
                        );
                    } else {
                        view.text(B::new(r.x, top + 16, r.w - 104, 44), value.text(), T::Body);
                    }
                    view.action(
                        4006,
                        B::new(r.x + r.w - 96, top + 16, 44, 44),
                        Symbol::Back,
                        Tone::Quiet,
                        "Élément précédent",
                    );
                    view.action(
                        4007,
                        B::new(r.x + r.w - 44, top + 16, 44, 44),
                        Symbol::Arrow,
                        Tone::Quiet,
                        "Élément suivant",
                    );
                } else if self.mode == Mode::Edit && self.data_choice(draft, *field) {
                    view.row(
                        4200 + *field as u16,
                        B::new(r.x, top + 16, r.w, 44),
                        Symbol::Arrow,
                        value.text(),
                    );
                } else {
                    view.text(B::new(r.x, top + 16, r.w, 44), value.text(), T::Body);
                }
            }
            if self.mode == Mode::Edit {
                view.button(
                    4002,
                    B::new(r.x + 52, self.layout.previous.y, r.w - 104, 44),
                    "Appliquer la révision",
                );
            }
            self.draw_data_pager(view, list.len(), self.data.fields);
            if let Draft::Memory(memory) = draft
                && matches!(memory.initial, Value::Array(_) | Value::Object(_))
                && self.mode == Mode::Edit
            {
                view.action(
                    4004,
                    B::new(r.x + r.w - 44, r.y, 44, 44),
                    Symbol::Plus,
                    Tone::Accent,
                    "Ajouter un élément typé",
                );
                if item(memory, self.data.item).is_some() {
                    view.action(
                        4005,
                        B::new(r.x + r.w - 140, r.y, 44, 44),
                        Symbol::Trash,
                        Tone::Quiet,
                        "Retirer cet élément",
                    );
                }
            }
        } else {
            if self.mode == Mode::Edit {
                view.action(
                    4001,
                    B::new(r.x + r.w - 44, r.y, 44, 44),
                    Symbol::Plus,
                    Tone::Accent,
                    "Créer cet élément",
                );
            }
            let p = self.workspace.project();
            let count = self.data_count();
            if count == 0 {
                view.text(
                    B::new(r.x, y, r.w, 64),
                    "Aucune configuration. Ajoutez un élément typé.",
                    T::Muted,
                );
            }
            for (index, at) in (self.data.offset..count).take(self.data_rows()).enumerate() {
                let mut label = labels::Label::new();
                match self.data.section {
                    Section::Providers => {
                        label.format(format_args!("{}", p.providers[at].name.as_str()))
                    }
                    Section::Connections => label.format(format_args!(
                        "{} · {:?}",
                        p.connections[at].name.as_str(),
                        p.connections[at].transport
                    )),
                    Section::Requests => label.format(format_args!(
                        "Requête {} · {}",
                        p.requests[at].id.0,
                        if p.requests[at].mutation() {
                            "modification"
                        } else {
                            "lecture"
                        }
                    )),
                    Section::Memories => label.format(format_args!(
                        "{} · {}",
                        p.memories[at].name.as_str(),
                        type_label(p.memories[at].kind)
                    )),
                    Section::Bindings => {}
                }
                view.row(
                    4050 + index as u16,
                    B::new(r.x, y + index as u16 * 60, r.w, 44),
                    Symbol::Note,
                    label.text(),
                );
            }
            self.draw_data_pager(view, count, self.data.offset);
        }
        Ok(())
    }
    fn draw_data_pager(&self, view: &mut View<'_>, count: usize, offset: usize) {
        if offset > 0 {
            view.action(
                30,
                self.layout.previous.bounds(),
                Symbol::Back,
                Tone::Quiet,
                "Champs précédents",
            );
        }
        if offset + self.data_rows() < count {
            view.action(
                31,
                self.layout.next.bounds(),
                Symbol::Arrow,
                Tone::Quiet,
                "Champs suivants",
            );
        }
    }
    fn data_value(&self, draft: &Draft, field: Field, label: &mut labels::Label) -> Result<bool> {
        use self::Field::*;
        let p = self.workspace.project();
        let mut editable = false;
        match draft {
            Draft::Provider(v) => {
                label.format(format_args!("{}", v.name.as_str()));
                editable = true;
            }
            Draft::Connection(v) => match field {
                Name => {
                    label.format(format_args!("{}", v.name.as_str()));
                    editable = true;
                }
                Provider => label.format(format_args!(
                    "{}",
                    p.providers
                        .iter()
                        .find(|p| p.id == v.provider)
                        .ok_or(Error::Invalid)?
                        .name
                        .as_str()
                )),
                Transport => label.format(format_args!("{:?}", v.transport)),
                Host => {
                    label.format(format_args!("{}", v.host.as_str()));
                    editable = true;
                }
                Port => {
                    label.format(format_args!("{}", v.port));
                    editable = true;
                }
                Tls => label.format(format_args!(
                    "{}",
                    if v.tls {
                        "Chiffrement TLS requis"
                    } else {
                        "TLS désactivé"
                    }
                )),
                Cleartext => label.format(format_args!(
                    "{}",
                    if v.allow_cleartext {
                        "Autorisé explicitement"
                    } else {
                        "Interdit"
                    }
                )),
                Authentication => label.format(format_args!(
                    "{}",
                    match v.authentication {
                        gen_studio::Authentication::None => "Aucune",
                        gen_studio::Authentication::Bearer(_) => "Jeton du coffre",
                        gen_studio::Authentication::Basic(_) => "Identifiant du coffre",
                        gen_studio::Authentication::ClientCertificate(_) =>
                            "Certificat client du coffre",
                    }
                )),
                CredentialSlot => {
                    label.format(format_args!(
                        "{}",
                        match v.authentication {
                            gen_studio::Authentication::None => 0,
                            gen_studio::Authentication::Bearer(slot)
                            | gen_studio::Authentication::Basic(slot)
                            | gen_studio::Authentication::ClientCertificate(slot) => slot,
                        }
                    ));
                    editable = v.authentication != gen_studio::Authentication::None;
                }
                _ => return Err(Error::Invalid),
            },
            Draft::Request(v) => match field {
                Connection => label.format(format_args!(
                    "{}",
                    p.connections
                        .iter()
                        .find(|c| c.id == v.connection)
                        .ok_or(Error::Invalid)?
                        .name
                        .as_str()
                )),
                Timeout => {
                    label.format(format_args!("{}", v.timeout_ms));
                    editable = true;
                }
                Output => label.format(format_args!(
                    "{}",
                    v.output
                        .and_then(|id| p.memories.iter().find(|m| m.id == id))
                        .map_or("Aucune", |m| m.name.as_str())
                )),
                InputMode => label.format(format_args!("{}", binding_mode(&v.input))),
                Input => {
                    binding_label(&v.input, label);
                    editable = !matches!(v.input, Binding::Source { .. });
                }
                Method | Path | Subscribe | Qos | Retain | Framing | FrameSize | LittleEndian
                | Unit | Function | Address | Count => match (&v.kind, field) {
                    (RequestKind::Http { method, .. }, Method) => {
                        label.format(format_args!("{method:?}"))
                    }
                    (
                        RequestKind::Http { path, .. } | RequestKind::WebSocket { path, .. },
                        Path,
                    ) => {
                        label.format(format_args!("{}", path.as_str()));
                        editable = true;
                    }
                    (RequestKind::Mqtt { topic, .. }, Path) => {
                        label.format(format_args!("{}", topic.as_str()));
                        editable = true;
                    }
                    (
                        RequestKind::WebSocket { subscribe, .. }
                        | RequestKind::Mqtt { subscribe, .. },
                        Subscribe,
                    ) => label.format(format_args!(
                        "{}",
                        if *subscribe {
                            "Lecture / abonnement"
                        } else {
                            "Envoi / mutation"
                        }
                    )),
                    (RequestKind::Mqtt { qos, .. }, Qos) => label.format(format_args!("{qos}")),
                    (RequestKind::Mqtt { retain, .. }, Retain) => {
                        label.format(format_args!("{retain}"))
                    }
                    (RequestKind::Tcp { framing }, Framing) => {
                        label.format(format_args!("{framing:?}"))
                    }
                    (RequestKind::Tcp { framing }, FrameSize) => {
                        label.format(format_args!(
                            "{}",
                            match framing {
                                gen_studio::Framing::Delimited(v) => u16::from(*v),
                                gen_studio::Framing::Fixed(v) => *v,
                                gen_studio::Framing::LengthPrefixed { bytes, .. } =>
                                    u16::from(*bytes),
                            }
                        ));
                        editable = true;
                    }
                    (
                        RequestKind::Tcp {
                            framing: gen_studio::Framing::LengthPrefixed { little_endian, .. },
                        },
                        LittleEndian,
                    ) => label.format(format_args!(
                        "{}",
                        if *little_endian {
                            "Petit-boutiste"
                        } else {
                            "Grand-boutiste"
                        }
                    )),
                    (RequestKind::Tcp { .. }, LittleEndian) => {
                        label.format(format_args!("Sans préfixe de longueur"))
                    }
                    (
                        RequestKind::Modbus {
                            unit,
                            function,
                            address,
                            count,
                        },
                        f,
                    ) => {
                        let value = match f {
                            Unit => u16::from(*unit),
                            Function => u16::from(*function),
                            Address => *address,
                            Count => *count,
                            _ => return Err(Error::Invalid),
                        };
                        label.format(format_args!("{value}"));
                        editable = true;
                    }
                    _ => return Err(Error::Invalid),
                },
                _ => return Err(Error::Invalid),
            },
            Draft::Memory(v) => match field {
                Name => {
                    label.format(format_args!("{}", v.name.as_str()));
                    editable = true;
                }
                Provider => label.format(format_args!(
                    "{}",
                    p.providers
                        .iter()
                        .find(|p| p.id == v.provider)
                        .ok_or(Error::Invalid)?
                        .name
                        .as_str()
                )),
                Type => label.format(format_args!("{}", type_label(v.kind))),
                Initial => {
                    format_value(&v.initial, label);
                    editable = true;
                }
                Persistent => label.format(format_args!(
                    "{}",
                    if v.persistent {
                        "Conservation chiffrée"
                    } else {
                        "Session uniquement"
                    }
                )),
                ItemType => {
                    if let Some(value) = item(v, self.data.item) {
                        label.format(format_args!(
                            "{} · élément {}",
                            type_label(value_kind(value)),
                            self.data.item + 1
                        ));
                    } else {
                        label.format(format_args!("Ajoutez un élément avec +"));
                    }
                }
                Item => {
                    if let Some(value) = item(v, self.data.item) {
                        format_value(value, label);
                        editable = !matches!(value, Value::Array(_) | Value::Object(_));
                    } else {
                        label.format(format_args!("Aucun élément"));
                    }
                }
                ItemKey => {
                    if let Value::Object(values) = &v.initial
                        && let Some((key, _)) = values.get(self.data.item)
                    {
                        label.format(format_args!("{key}"));
                        editable = true;
                    }
                }
                _ => return Err(Error::Invalid),
            },
        }
        Ok(editable)
    }
    fn data_choice(&self, draft: &Draft, field: Field) -> bool {
        match draft {
            Draft::Provider(_) => false,
            Draft::Connection(value) => match field {
                Field::Provider | Field::Transport | Field::Cleartext => true,
                Field::Tls => value.transport != Transport::ModbusTcp,
                Field::Authentication => {
                    value.tls
                        && matches!(
                            value.transport,
                            Transport::Http
                                | Transport::WebSocket
                                | Transport::Mqtt311
                                | Transport::Mqtt5
                        )
                }
                _ => false,
            },
            Draft::Request(value) => match field {
                Field::Connection
                | Field::Method
                | Field::Subscribe
                | Field::Qos
                | Field::Retain
                | Field::Framing
                | Field::Output
                | Field::InputMode => true,
                Field::LittleEndian => matches!(
                    value.kind,
                    RequestKind::Tcp {
                        framing: Framing::LengthPrefixed { .. }
                    }
                ),
                _ => false,
            },
            Draft::Memory(value) => match field {
                Field::Provider | Field::Type | Field::Persistent => true,
                Field::ItemType => item(value, self.data.item).is_some(),
                _ => false,
            },
        }
    }
}
