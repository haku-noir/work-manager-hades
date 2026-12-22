//! 決まった名前の一覧。表と返事には、ここにある名前で書く。

/// 値と名前の組から、名前を返す・名前から戻す型を作る。
macro_rules! names {
    ($($(#[$meta:meta])* $name:ident { $($(#[$note:meta])* $value:ident = $text:literal,)+ })+) => {$(
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum $name {
            $($(#[$note])* $value,)+
        }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$value,)+];

            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$value => $text,)+
                }
            }

            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| value.name() == name)
            }
        }
    )+};
}

pub(crate) use names;

#[cfg(test)]
mod tests;
