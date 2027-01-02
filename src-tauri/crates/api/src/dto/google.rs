use serde_json::Value;

use super::common::{Ctx, Dto, object, one_of};
use crate::db::columns::{StringEnum, string_enum};
use crate::error::Issue;

string_enum! {
    /// The language of the page the browser shows when the Google login comes back.
    pub enum PageLanguage { En = "en", Pt = "pt" }
}

impl PageLanguage {
    /// The first supported language in an `Accept-Language` header, in the order the
    /// browser lists them; English when none is supported.
    pub fn from_accept_language(header: Option<&str>) -> Self {
        header
            .into_iter()
            .flat_map(|value| value.split(','))
            .filter_map(|part| part.split(';').next())
            .filter_map(|tag| tag.trim().split('-').next().map(str::to_ascii_lowercase))
            .find_map(|primary| <Self as StringEnum>::parse(&primary))
            .unwrap_or(Self::En)
    }
}

/// `startConnectQuery`: the app's language, for the page the browser shows at the end.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StartConnectQuery {
    pub language: Option<PageLanguage>,
}

impl Dto for StartConnectQuery {
    fn parse(input: &Value) -> Result<Self, Vec<Issue>> {
        let mut ctx = Ctx::new();
        let fields = object(&mut ctx, input, "");
        let language = fields.optional(&mut ctx, "language", one_of);
        ctx.finish(Self { language })
    }
}
