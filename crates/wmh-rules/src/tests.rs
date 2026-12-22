//! 操作を、メモリの上の世界に当てて確かめる。

use std::{convert::Infallible, string::String, vec::Vec};

use crate::{change::*, ids::*, refs::*, reject::*, rows::*, *};

use world::*;

mod broken;
mod examples;
mod flow;
mod leaks;
mod world;

/// 何もない状態。
pub struct Empty;

impl View for Empty {
    type Error = Infallible;

    fn object(&self, _: Obj) -> Result<Option<Object>, Infallible> {
        Ok(None)
    }

    fn is_empty(&self) -> Result<bool, Infallible> {
        Ok(true)
    }

    fn text_audience(&self, _: TextId) -> Result<TextAudience, Infallible> {
        Ok(TextAudience::Missing)
    }

    fn admins(&self) -> Result<Vec<ActorId>, Infallible> {
        Ok(Vec::new())
    }

    fn same_text(&self, _: TextId, _: &str) -> Result<bool, Infallible> {
        Ok(false)
    }

    fn derived(&self, _: Obj) -> Result<Vec<Obj>, Infallible> {
        Ok(Vec::new())
    }
}
