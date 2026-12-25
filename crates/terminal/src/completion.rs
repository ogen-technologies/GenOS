//! Complete the final token using the execution lexer. Escape the entire
//! replacement, including any directory names, before returning it to the UI.
use super::*;
use parse::Completion;
impl Session {
    pub fn complete(&self, line: &str, host: &mut impl Host) -> Result<Text> {
        let (prefix, word, kind) = parse::completion(line)?;
        if word.contains('$') {
            // Never replace a variable reference with its potentially private value.
            return Err(Error::Syntax);
        }
        let literal = self.expand(&word)?;
        let mut choices = Vec::new();
        let data;
        let mut stem = "";
        let mut needle = literal.as_str();
        match kind {
            Completion::Command => choices.extend(COMMANDS.iter().map(|s| s.name)),
            Completion::Application => {
                let Output::Text(list) = host.system(Command::Apps, &[])? else {
                    return Err(Error::Unavailable);
                };
                data = list;
                choices.extend(data.lines().filter_map(|s| s.split_whitespace().next()));
            }
            Completion::File => {
                if let Some(i) = needle.rfind('/') {
                    (stem, needle) = needle.split_at(i + 1)
                }
                let path = self.path(if stem.is_empty() { "." } else { stem })?;
                data = read_path(host, &path, F::List(&path))?;
                choices.extend(data.lines());
            }
        }
        choices.retain(|v| v.starts_with(needle) && safe(v));
        let mut common = *choices.first().ok_or(Error::NotFound)?;
        for choice in &choices[1..] {
            while !choice.starts_with(common) {
                common = &common[..common.char_indices().next_back().ok_or(Error::Syntax)?.0]
            }
        }
        if choices.len() > 1 && common == needle {
            let bytes = choices.iter().map(|x| x.len()).sum::<usize>() + choices.len() - 1;
            if bytes > MAX_OUTPUT {
                return Err(Error::Capacity);
            }
            let mut list = Zeroizing::new(String::with_capacity(bytes));
            for (i, choice) in choices.into_iter().enumerate() {
                if i != 0 {
                    list.push('\n');
                }
                list.push_str(choice);
            }
            return Ok(list);
        }
        let mut result = Zeroizing::new(String::with_capacity(LINE));
        result.push_str(prefix);
        for c in stem.chars().chain(common.chars()) {
            let escape = c.is_whitespace() || "<>;|&$'\"\\".contains(c);
            if result.len() + c.len_utf8() + usize::from(escape) > LINE {
                return Err(Error::Capacity);
            }
            if escape {
                result.push('\\')
            }
            result.push(c)
        }
        if choices.len() == 1 && !common.ends_with('/') && result.len() < LINE {
            result.push(' ')
        }
        Ok(result)
    }
}
