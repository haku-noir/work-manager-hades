//! 操作を、メモリの上の世界に当てて確かめる。

use std::{string::String, vec::Vec};

use crate::{change::*, ids::*, refs::*, reject::*, rows::*, *};

use world::*;

mod broken;
mod examples;
mod flow;
mod leaks;
mod rights;
pub(crate) mod world;
