use crate::{
    account::{Account, CloudError},
    catalog::AppId,
};
pub type Query = crate::text::TextBuffer<64>;
mod session;
pub use session::{
    Mode, Request, RequestId, Response, SearchContext, Session, Status, Suggestion, Target,
};
pub(crate) fn normalized(c: char) -> char {
    match c {
        'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
        'à' | 'â' | 'À' | 'Â' => 'a',
        'î' | 'ï' | 'Î' | 'Ï' => 'i',
        'ô' | 'Ô' => 'o',
        'ù' | 'û' | 'ü' | 'Ù' | 'Û' | 'Ü' => 'u',
        'ç' | 'Ç' => 'c',
        'ÿ' | 'Ÿ' => 'y',
        'Œ' => 'œ',
        _ => c.to_ascii_lowercase(),
    }
}
pub fn matches(name: &str, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    name.char_indices().any(|(index, _)| {
        let mut haystack = name[index..].chars().map(normalized);
        query
            .chars()
            .map(normalized)
            .all(|c| haystack.next() == Some(c))
    })
}
pub fn result(query: &Query, index: usize) -> Option<AppId> {
    AppId::ALL
        .into_iter()
        .filter(|a| matches(a.name(), query.as_str()))
        .nth(index)
}
/// Provider receives a bounded query only on explicit submission. No widget
/// fields, private notes or ambient search-as-you-type traffic are included.
pub trait ServiceSearchProvider {
    fn submit(&mut self, request: &Request) -> Result<(), CloudError>;
}
pub fn submit(
    account: &Account,
    consent: bool,
    request: &Request,
    provider: &mut impl ServiceSearchProvider,
) -> Result<(), CloudError> {
    account.authorize_query(consent)?;
    provider.submit(request)
}
pub struct UnavailableProvider;
impl ServiceSearchProvider for UnavailableProvider {
    fn submit(&mut self, _: &Request) -> Result<(), CloudError> {
        Err(CloudError::Unavailable)
    }
}
