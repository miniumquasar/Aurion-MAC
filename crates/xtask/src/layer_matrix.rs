//! The allowed-dependency matrix of 05_ARCHITECTURE.md section 3 (INV-A01), alone in this file so
//! FROZEN.lock can hold it (F1, AC31): a change to the matrix fails INV-V07 until the owner
//! approves it by writing the new hash into FROZEN.lock.

/// The row or column of the matrix that a workspace package belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Money,
    /// `aurion-sys-volume`: the one crate allowed `unsafe` code (owner
    /// decision of 2026-11-18); only L0, the app and the cli may use it.
    Sys,
    L0,
    L1,
    L2,
    CartApi,
    L3,
    Cart,
    L4,
    L5,
    L6,
    L7,
    Cli,
    App,
    Xtask,
}

/// The group of a workspace package, by its name. `None` for a name the
/// architecture does not list.
pub(crate) fn group_of(name: &str) -> Option<Group> {
    /// `aurion-cart-<id>` for the eight cartridges, and the US sales tax
    /// adapter, which counts as `cart-*`.
    const CARTRIDGES: [&str; 9] = [
        "aurion-cart-uk",
        "aurion-cart-ae",
        "aurion-cart-de",
        "aurion-cart-fr",
        "aurion-cart-eu",
        "aurion-cart-us",
        "aurion-cart-in",
        "aurion-cart-bd",
        "aurion-cart-us-sales",
    ];
    match name {
        "aurion-money" => Some(Group::Money),
        "aurion-sys-volume" => Some(Group::Sys),
        "aurion-l0-platform" => Some(Group::L0),
        "aurion-l1-ledger" => Some(Group::L1),
        "aurion-l2-subledger" => Some(Group::L2),
        "aurion-cartridge-api" => Some(Group::CartApi),
        "aurion-l3-jurisdiction" => Some(Group::L3),
        "aurion-l4-practice" => Some(Group::L4),
        "aurion-l5-review" => Some(Group::L5),
        "aurion-l6-readmodels" => Some(Group::L6),
        "aurion-l7-strategy" => Some(Group::L7),
        "aurion-cli" => Some(Group::Cli),
        "aurion-app" => Some(Group::App),
        "xtask" => Some(Group::Xtask),
        _ if CARTRIDGES.contains(&name) => Some(Group::Cart),
        _ => None,
    }
}

/// Whether a package of group `from` may depend on a package of group `to`.
pub(crate) fn allowed(from: Group, to: Group) -> bool {
    use Group::{App, Cart, CartApi, Cli, L0, L1, L2, L3, L4, L5, L6, L7, Money, Sys, Xtask};
    match from {
        Money | Sys | Xtask => false,
        L0 => matches!(to, Sys),
        L1 => matches!(to, Money | L0),
        L2 => matches!(to, Money | L1),
        CartApi => matches!(to, Money),
        Cart => matches!(to, Money | CartApi),
        L3 => matches!(to, Money | L0 | L1 | L2 | CartApi | Cart),
        L4 => matches!(to, Money | L0 | L1 | L2 | CartApi | L3),
        L5 => matches!(to, Money | L0 | L1 | L2 | CartApi | L3 | L4),
        L6 => matches!(to, Money | L0 | L1 | L2 | CartApi | L3 | L4 | L5),
        L7 => matches!(to, Money | L0 | L1 | L2 | CartApi | L3 | L4 | L5 | L6),
        // The app is the composition root: every column, the cli included.
        App => !matches!(to, App | Xtask),
        // Every column but its own.
        Cli => !matches!(to, Cli | App | Xtask),
    }
}
