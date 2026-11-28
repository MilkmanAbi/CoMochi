//! The agent's own desktop, as the engine sees it. The daemon implements this;
//! inside that desktop there is a second engine that does the actual work.

use comochi_proto::{Request, Response};
use serde_json::Value;

pub trait SeparateDesktop {
    /// Starts it if it is not running or starting. Returns what to tell the
    /// caller, which may be that the person still has to sign in.
    fn open(&mut self) -> Result<String, String>;
    /// Ends it, closing everything running there.
    fn close(&mut self) -> Result<String, String>;
    /// Shows or hides the window the person can watch through.
    fn show(&mut self, visible: bool) -> Result<String, String>;
    /// Turns the Windows feature it needs on or off. Asks for administrator
    /// approval.
    fn enable(&mut self, on: bool) -> Result<String, String>;
    /// One line for `status` and `mode`.
    fn status(&mut self) -> String;
    /// Running or starting.
    fn is_open(&mut self) -> bool;
    /// Runs an agent call inside it. `hello` carries the session's limits.
    fn call(&mut self, request: &Request, hello: &Value) -> Response;
    /// Called every few seconds.
    fn tick(&mut self) {}
}
