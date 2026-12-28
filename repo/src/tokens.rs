//! Where the tokens for servers come from

use crate::remote::PATIENCE;
#[cfg(target_arch = "wasm32")]
use crate::time::timeout;
use binc_protocol::url::DocumentUrl;
use std::pin::Pin;
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use tokio::time::timeout;

/// What a server needs to let somebody in
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    /// Whose it is: an id that never changes, or nothing if it isn't known. Changes that somebody has not sent yet
    /// are never sent with the token of somebody else.
    pub person: String,
}

/// An error is a reason why there is no token at the moment. It is tried again later.
#[cfg(not(target_arch = "wasm32"))]
pub type TokenFuture = Pin<Box<dyn Future<Output = Result<Option<Token>, String>> + Send>>;
#[cfg(target_arch = "wasm32")]
pub type TokenFuture = Pin<Box<dyn Future<Output = Result<Option<Token>, String>>>>;

/// Gives tokens for servers, such as `Logins` from the crate `binc-login`. Used with `Repo::with_tokens`.
pub trait Tokens: Send + Sync {
    /// A token for a server, or `None` if nobody has logged in there. This is asked before every connection.
    /// `refused` is one that the server didn't accept any more, so another one is needed. The path of the address
    /// has no meaning.
    ///
    /// The future may be dropped before it is done.
    fn token(&self, server: &DocumentUrl, refused: Option<String>) -> TokenFuture;
}

/// What a connection uses
#[derive(Clone, Default)]
pub(crate) struct Access {
    /// The one that the application has set. It goes first.
    pub fixed: String,
    pub tokens: Option<Arc<dyn Tokens>>,
}

impl Access {
    pub async fn token(
        &self,
        server: &DocumentUrl,
        refused: Option<String>,
    ) -> Result<Token, String> {
        match &self.tokens {
            Some(tokens) if self.fixed.is_empty() => {
                match timeout(PATIENCE, tokens.token(server, refused)).await {
                    Ok(token) => Ok(token?.unwrap_or_default()),
                    Err(_) => Err("getting a token takes too long".to_string()),
                }
            }
            _ => Ok(Token {
                text: self.fixed.clone(),
                person: String::new(),
            }),
        }
    }
}
