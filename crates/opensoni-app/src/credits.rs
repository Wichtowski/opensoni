//! The Credits page: what OpenSoni builds on, and the licences that ask for credit.

use gpui::{AnyElement, prelude::*};

use crate::theme;

const CREDITS: [(&str, &str); 5] = [
    (
        "WH-1000XM5 pictures",
        "Rendered from “Sony wh 1000xm5” by Angelica_Andreasson on Sketchfab, licensed CC BY 4.0. \
         Changed: matte materials, a black version, cropped. The pictures stay under CC BY 4.0.",
    ),
    (
        "WH-1000XM4 pictures",
        "Rendered from “SONY headphone WH-1000XM4” by Chizuko V on Sketchfab, licensed CC BY 4.0. \
         Changed: recoloured black and silver from blue, the L and R inside the cups removed, \
         matte, smooth shading, cropped. \
         The pictures stay under CC BY 4.0.",
    ),
    (
        "Protocol research",
        "Plutoberth/SonyHeadphonesClient and mos9527/SonyHeadphonesClient, both MIT.",
    ),
    ("User interface", "GPUI from the Zed editor, Apache 2.0."),
    (
        "Sony",
        "OpenSoni is an independent project, not affiliated with or endorsed by Sony. \
         The name is used only to describe compatible headphones.",
    ),
];

pub fn rows() -> Vec<AnyElement> {
    CREDITS
        .into_iter()
        .map(|(title, text)| theme::row(title, Some(text.into()), gpui::div()).into_any_element())
        .collect()
}
