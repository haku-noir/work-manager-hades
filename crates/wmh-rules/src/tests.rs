//! 操作を、メモリの上の世界に当てて確かめる。

#![allow(clippy::disallowed_methods, reason = "世界の中身を直接見る")]

use std::{string::String, vec::Vec};

use crate::{change::*, ids::*, refs::*, reject::*, rows::*, *};

use world::*;

mod accept;
mod achieve;
mod always;
mod artifacts;
mod broken;
mod cancel;
mod conclude;
mod docs;
mod examples;
mod flow;
mod goals;
mod in_person;
mod leaks;
mod links;
mod questions;
mod review;
mod rights;
pub(crate) mod runs;
mod scenes;
mod tasks;
mod texts;
mod turns;
mod visibility;

pub(crate) mod world;
