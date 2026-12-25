//! OGDP/5's bounded identity dictionary; legacy trees remain read-only codecs.
use super::*;

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], Error> {
        let b = self.0.get(..n).ok_or(Error::Invalid)?;
        self.0 = &self.0[n..];
        Ok(b)
    }
    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn int(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| Error::Invalid)?,
        ))
    }
    fn name(&mut self) -> Result<Text<NAME_BYTES>, Error> {
        let n = usize::from(self.byte()?);
        Tree::name(core::str::from_utf8(self.take(n)?).map_err(|_| Error::Invalid)?)
    }
    fn legacy_items(&mut self) -> Result<[Option<Item>; SLOTS], Error> {
        let mut out = [None; SLOTS];
        for item in &mut out {
            *item = match self.byte()? {
                0 => None,
                1 => Some(Item::App(AppId(
                    self.take(32)?.try_into().map_err(|_| Error::Invalid)?,
                ))),
                2 => Some(Item::Folder(FolderId(self.int()?))),
                _ => return Err(Error::Invalid),
            };
        }
        Ok(out)
    }
}
impl Tree {
    pub(crate) fn encode(&self, output: &mut [u8; MAX_BYTES]) -> usize {
        let mut apps = [None; gen_app_contract::APP_CAPACITY];
        let mut n = 0;
        for item in self
            .root
            .iter()
            .chain(
                self.folders
                    .iter()
                    .flatten()
                    .flat_map(|f| f.children.iter()),
            )
            .flatten()
        {
            if let Item::App(id) = *item
                && id != AppId::Terminal
            {
                apps[n] = Some(id);
                n += 1;
            }
        }
        let reference = |item: Option<Item>| -> u8 {
            match item {
                None => 0,
                // 1..64, 65..76 and 77..84 retain the legacy meanings.
                Some(Item::App(AppId::Terminal)) => 85,
                Some(Item::App(id)) => {
                    1 + apps
                        .iter()
                        .position(|v| *v == Some(id))
                        .expect("validated app") as u8
                }
                Some(Item::Folder(id)) => {
                    65 + self
                        .folders
                        .iter()
                        .position(|v| v.as_ref().is_some_and(|f| f.id == id))
                        .expect("validated folder") as u8
                }
                Some(Item::Category(id)) => {
                    77 + self
                        .categories
                        .iter()
                        .position(|v| v.as_ref().is_some_and(|c| c.id == id))
                        .expect("validated category") as u8
                }
            }
        };
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            output[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(&[u8::from(self.catalogued)]);
        put(&self.next_id.to_le_bytes());
        put(&self.next_category.to_le_bytes());
        put(&[n as u8]);
        for id in apps.iter().flatten() {
            put(&id.0);
        }
        for folder in &self.folders {
            let Some(f) = folder else {
                put(&[0]);
                continue;
            };
            put(&[1]);
            put(&f.id.0.to_le_bytes());
            put(&[f.name.as_str().len() as u8]);
            put(f.name.as_str().as_bytes());
            put(&[f.children.iter().flatten().count() as u8]);
            for item in f.children.iter().flatten() {
                put(&[reference(Some(*item))]);
            }
        }
        for category in &self.categories {
            let Some(c) = category else {
                put(&[0]);
                continue;
            };
            put(&[1]);
            put(&c.id.0.to_le_bytes());
            put(&[c.name.as_str().len() as u8]);
            put(c.name.as_str().as_bytes());
        }
        put(&[self.count(None) as u8]);
        for item in self.root.iter().flatten() {
            put(&[reference(Some(*item))]);
        }
        for item in self.favorites {
            put(&[reference(item)]);
        }
        at
    }
    pub(crate) fn decode_v5(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader(bytes);
        let mut tree = Self::new();
        tree.root.fill(None);
        tree.favorites.fill(None);
        tree.catalogued = match r.byte()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Invalid),
        };
        tree.next_id = r.int()?;
        tree.next_category = r.int()?;
        let n = usize::from(r.byte()?);
        if n > gen_app_contract::APP_CAPACITY {
            return Err(Error::Full);
        }
        let mut apps = [None; gen_app_contract::APP_CAPACITY];
        for i in 0..n {
            let id = AppId(r.take(32)?.try_into().map_err(|_| Error::Invalid)?);
            if id == AppId([0; 32]) || id == AppId::Terminal || apps[..i].contains(&Some(id)) {
                return Err(Error::Invalid);
            }
            apps[i] = Some(id);
        }
        let mut children = [[0; FOLDER_ENTRIES]; FOLDERS];
        for (i, folder) in tree.folders.iter_mut().enumerate() {
            *folder = match r.byte()? {
                0 => None,
                1 => {
                    let id = FolderId(r.int()?);
                    let name = r.name()?;
                    let len = usize::from(r.byte()?);
                    if len > FOLDER_ENTRIES {
                        return Err(Error::Full);
                    }
                    children[i][..len].copy_from_slice(r.take(len)?);
                    if children[i][..len].contains(&0) {
                        return Err(Error::Invalid);
                    }
                    Some(Folder {
                        id,
                        name,
                        children: [None; FOLDER_ENTRIES],
                    })
                }
                _ => return Err(Error::Invalid),
            };
        }
        for category in &mut tree.categories {
            *category = match r.byte()? {
                0 => None,
                1 => Some(Category {
                    id: CategoryId(r.int()?),
                    name: r.name()?,
                }),
                _ => return Err(Error::Invalid),
            };
        }
        let resolve = |code: u8| -> Result<Option<Item>, Error> {
            Ok(match code {
                0 => None,
                85 => Some(Item::App(AppId::Terminal)),
                1..=64 => Some(Item::App(
                    apps[usize::from(code - 1)].ok_or(Error::Invalid)?,
                )),
                65..=76 => Some(Item::Folder(
                    tree.folders[usize::from(code - 65)]
                        .as_ref()
                        .ok_or(Error::Invalid)?
                        .id,
                )),
                77..=84 => Some(Item::Category(
                    tree.categories[usize::from(code - 77)]
                        .as_ref()
                        .ok_or(Error::Invalid)?
                        .id,
                )),
                _ => return Err(Error::Invalid),
            })
        };
        let mut decoded = [[None; FOLDER_ENTRIES]; FOLDERS];
        for (out, input) in decoded.iter_mut().zip(children) {
            for (item, code) in out.iter_mut().zip(input) {
                *item = resolve(code)?;
            }
        }
        let len = usize::from(r.byte()?);
        if len > MAX_ENTRIES {
            return Err(Error::Full);
        }
        let mut root = [None; MAX_ENTRIES];
        for item in &mut root[..len] {
            *item = Some(resolve(r.byte()?)?.ok_or(Error::Invalid)?);
        }
        let mut favorites = [None; SLOTS];
        for item in &mut favorites {
            *item = resolve(r.byte()?)?;
        }
        if !r.0.is_empty() {
            return Err(Error::Invalid);
        }
        tree.root = root;
        tree.favorites = favorites;
        for (folder, entries) in tree.folders.iter_mut().zip(decoded) {
            if let Some(folder) = folder {
                folder.children = entries;
            }
        }
        tree.validate()?;
        // Reject unused dictionary entries as non-canonical, not hidden state.
        if apps.iter().flatten().any(|id| !tree.contains(*id)) {
            return Err(Error::Invalid);
        }
        Ok(tree)
    }
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader(bytes);
        let mut tree = Self::new();
        tree.root.fill(None);
        tree.next_id = r.int()?;
        tree.favorites = r.legacy_items()?;
        tree.root[..SLOTS].copy_from_slice(&tree.favorites);
        for folder in &mut tree.folders {
            *folder = match r.byte()? {
                0 => None,
                1 => {
                    let id = FolderId(r.int()?);
                    let name = r.name()?;
                    let mut children = [None; FOLDER_ENTRIES];
                    children[..SLOTS].copy_from_slice(&r.legacy_items()?);
                    Some(Folder { id, name, children })
                }
                _ => return Err(Error::Invalid),
            };
        }
        if !r.0.is_empty() {
            return Err(Error::Invalid);
        }
        tree.validate()?;
        Ok(tree)
    }
}
