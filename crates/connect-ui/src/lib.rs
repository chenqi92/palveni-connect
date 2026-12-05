//! What the interfaces of the control server (`palveni-connect console`,
//! `/admin`) and of the home node (`paln`, its web page) share: the
//! terminal colours, banner and language, the SVG pictures of the terminal
//! for the documentation, and the web stylesheet.

pub mod svg;
pub mod text;
pub mod theme;

/// The stylesheet of both web interfaces, compiled into each binary.
pub const WEB_STYLES: &str = include_str!("../web/app.css");
