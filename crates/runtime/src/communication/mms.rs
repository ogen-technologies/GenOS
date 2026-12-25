//! Authenticated metadata and text ranges, evaluated only in the service actor.
use super::*;
use gen_app_contract::communication::{MmsDetail, MmsPart, MmsPreview};
fn short<const N: usize>(input: &str) -> Text<N> {
    let mut out = Zeroizing::new([0u8; N]);
    let mut len = 0;
    for c in input.chars() {
        let c = if c.is_control()
            || matches!(c,'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
        {
            ' '
        } else {
            c
        };
        let mut bytes = [0; 4];
        let s = c.encode_utf8(&mut bytes);
        if len + s.len() > N {
            break;
        }
        out[len..len + s.len()].copy_from_slice(s.as_bytes());
        len += s.len();
    }
    Text::literal(core::str::from_utf8(&out[..len]).unwrap_or(""))
}
impl<D: BlockDevice> Runtime<D> {
    pub(super) fn communication_mms(
        &mut self,
        manager: &ApplicationManager,
        id: HistoryId,
        read: Option<(u64, u8, u32)>,
    ) -> Result<MmsDetail, AppError> {
        let journal_id = journal_id(id)?;
        let source = self.read_mms_detail(manager, journal_id)?;
        if read.is_some_and(|(revision, _, _)| revision != source.revision) {
            return Err(AppError::StaleInstance);
        }
        let mut out = MmsDetail {
            id,
            revision: source.revision,
            state: history_state(source.state),
            subject: short(source.subject.as_str()),
            parts: [const { None }; gen_app_contract::communication::PARTS],
            // The radio owner must explicitly admit the operator profile and
            // route before a retrieval capability can be published.
            can_retrieve: false,
            network: Text::EMPTY,
            preview: None,
        };
        if let Some(summary) = source.content.as_ref() {
            for (i, part) in summary
                .parts
                .iter()
                .enumerate()
                .filter_map(|(i, p)| p.as_ref().map(|p| (i, p)))
            {
                out.parts[i] = Some(MmsPart {
                    index: i as u8,
                    name: short(part.name.as_str()),
                    media_type: short(part.media_type.as_str()),
                    bytes: part.length,
                    text_preview: part.media_type.as_str().eq_ignore_ascii_case("text/plain")
                        && matches!(part.charset, None | Some(3 | 106)),
                });
            }
        }
        if let Some((revision, part, offset)) = read {
            let selected = out
                .parts
                .iter()
                .flatten()
                .find(|p| p.index == part)
                .ok_or(AppError::Invalid)?;
            if !selected.text_preview || offset > selected.bytes {
                return Err(AppError::Unsupported);
            }
            let mut preview = MmsPreview {
                part,
                offset,
                next: None,
                text: Text::EMPTY,
                error: None,
            };
            let mut bytes = Zeroizing::new([0u8; 515]);
            let result = (|| {
                let count = self.read_mms_part(
                    manager,
                    journal_id,
                    revision,
                    part,
                    offset,
                    &mut bytes[..],
                )?;
                let ascii = source
                    .content
                    .as_ref()
                    .and_then(|s| s.parts.get(part as usize))
                    .and_then(Option::as_ref)
                    .is_some_and(|p| p.charset == Some(3));
                if ascii && !bytes[..count].is_ascii() {
                    return Err(AppError::Unsupported);
                }
                let valid = match core::str::from_utf8(&bytes[..count]) {
                    Ok(text) => text,
                    Err(e) if e.error_len().is_none() && count == bytes.len() => {
                        core::str::from_utf8(&bytes[..e.valid_up_to()])
                            .map_err(|_| AppError::Invalid)?
                    }
                    Err(_) => return Err(AppError::Unsupported),
                };
                let mut end = valid.len().min(512);
                while !valid.is_char_boundary(end) {
                    end -= 1;
                }
                if end == 0 && offset < selected.bytes {
                    return Err(AppError::Invalid);
                }
                let consumed = offset.checked_add(end as u32).ok_or(AppError::Invalid)?;
                preview.text = paragraph(&valid[..end])?;
                preview.next = (consumed < selected.bytes).then_some(consumed);
                Ok(())
            })();
            preview.error = result.err();
            out.preview = Some(preview);
        }
        if !out.valid() {
            return Err(AppError::Invalid);
        }
        Ok(out)
    }
}
