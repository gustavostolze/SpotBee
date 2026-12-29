//! Ilustrações vetoriais originais compartilhadas entre as duas interfaces.
use resvg::{tiny_skia, usvg};

pub const COVERS: usize = 10;
pub const LOGO: usize = 10;
pub const NOTES: usize = 11;
pub const HEART: usize = 12;
pub const LIKED: usize = 13;
pub const SEARCH: usize = 14;
pub const PREV: usize = 15;
pub const PLAY: usize = 16;
pub const PAUSE: usize = 17;
pub const NEXT: usize = 18;
pub const VOLUME: usize = 19;
pub const TIME: usize = 20;
pub const BARS: usize = 21;
pub const LIST: usize = 22;

pub type Bitmap = tiny_skia::Pixmap;

pub fn assets() -> Result<Vec<Bitmap>, Box<dyn std::error::Error>> {
    let mut output = Vec::new();
    for i in 0..COVERS {
        let mut cover = raster(&landscape(i), 480)?;
        let mut seed = 13u32;
        for px in cover.data_mut().as_chunks_mut::<4>().0 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = (seed >> 28) as i16 - 8;
            for c in &mut px[0..3] {
                *c = (i16::from(*c) + noise).clamp(0, 255) as u8;
            }
        }
        output.push(cover);
    }

    let heart = "M12 21 3.6 12C-1 6 6 0 12 6 18 0 25 6 20.4 12Z";
    for (path, color, fill) in [
        ("M12 1 22 6.5V17.5L12 23 2 17.5V6.5Z", "#ffbf41", true),
        (
            "M9 17V5L20 3V15 M9 17a3 3 0 1 1-6 0 3 3 0 1 1 6 0M20 15a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
            "#ffbf41",
            false,
        ),
        (heart, "#bbbcc3", false),
        (heart, "#ffbf41", true),
        (
            "M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 1 1 13 0 M15.5 15.5 21 21",
            "#999ca7",
            false,
        ),
        ("M5 5H7V19H5ZM19 5 8 12 19 19Z", "#e8e8ec", true),
        ("M7 4 20 12 7 20Z", "#15161b", true),
        ("M6 5H10V19H6ZM14 5H18V19H14Z", "#15161b", true),
        ("M17 5H19V19H17ZM5 5 16 12 5 19Z", "#e8e8ec", true),
        (
            "M3 9H7L12 5V19L7 15H3ZM16 9Q19 12 16 15M19 6Q25 12 19 18",
            "#c4c6cf",
            false,
        ),
        (
            "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M12 7V12L15 14",
            "#969aa5",
            false,
        ),
        ("M5 17V10 M10 17V5 M15 17V8 M20 17V12", "#ffbf41", false),
        (
            "M3 6H15M3 11H15M3 16H10M15 15 21 18 15 21Z",
            "#979aa5",
            false,
        ),
    ] {
        let (stroke, paint) = if fill {
            ("none", color)
        } else {
            (color, "none")
        };
        let extra = if output.len() == LOGO {
            r##"<path stroke="#171719" stroke-width="2" stroke-linecap="round" d="M7 11V13M10.3 8V16M13.7 6V18M17 10V14"/>"##
        } else {
            ""
        };
        output.push(raster(&format!(r#"<path d="{path}" fill="{paint}" stroke="{stroke}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>{extra}"#),64)?);
    }
    Ok(output)
}

fn raster(body: &str, size: u32) -> Result<Bitmap, Box<dyn std::error::Error>> {
    let dim = if size == 64 { 24 } else { 480 };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {dim} {dim}">{body}</svg>"#
    );
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default())?;
    let mut image = Bitmap::new(size, size).ok_or("dimensão inválida")?;
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut image.as_mut());
    Ok(image)
}

fn landscape(i: usize) -> String {
    let (sky, sand, sun, far, mid, dark) = [
        ("dd5535", "ffbd54", "fff0a6", "c5512a", "762e29", "211c28"),
        ("143653", "7cbebc", "ebdbaf", "467c8b", "294d67", "0d2839"),
        ("824378", "fab2bc", "ffe3dc", "cf5c85", "762e61", "251634"),
        ("3d6149", "c8d795", "ffde88", "799850", "446843", "152e30"),
        ("222475", "a0b5f8", "bacbff", "5e62c9", "37389d", "141b4b"),
        ("dcaa66", "ffe4ae", "fff9c1", "ca6a40", "8a422c", "302638"),
        ("482f73", "b4a1e8", "ffe7d2", "9155ab", "4e3983", "19162e"),
        ("c52e46", "fc7754", "ffe8b0", "a52043", "701c3e", "26162a"),
        ("335355", "79a7a1", "dcead6", "387478", "195163", "0b2f37"),
        ("495791", "f99970", "fff3aa", "c25c57", "6d354b", "221433"),
    ][i];
    let cx = [260, 120, 370, 200, 290, 100, 310, 150, 320, 240][i];
    let radius = [112, 64, 100, 77, 153, 84, 91, 137, 58, 119][i];
    let hills = if i % 2 == 1 {
        "translate(480 0) scale(-1 1)"
    } else {
        ""
    };
    format!(
        r##"<defs>
    <linearGradient id="sky" x2="0" y2="1"><stop stop-color="#{sky}"/><stop offset=".62" stop-color="#{sand}"/></linearGradient>
    <linearGradient id="lake" x2="0" y2="1"><stop stop-color="#{sand}"/><stop offset="1" stop-color="#{mid}"/></linearGradient>
    </defs>
    <rect width="480" height="480" fill="url(#sky)"/>
    <circle cx="{cx}" cy="191" r="{radius}" fill="#{sun}"/>
    <g transform="{hills}">
    <path fill="#{far}" d="M0 211L36 180 50 185 66 176 128 209 160 197 226 234 258 226 282 239 338 209 371 215 480 132V335H0Z"/>
    <path fill="#{mid}" d="M480 188L443 202 421 221 389 227 361 249 321 254 281 272 213 290 139 281 91 226 56 218 0 194V330H480Z"/>
    <path fill="#{dark}" d="M0 204L49 217 76 239 102 242 128 257 141 257 177 278 205 283 243 305H0Z"/>
    <rect y="304" width="480" height="176" fill="url(#lake)"/>
    <path fill="#{sun}" opacity=".8" d="M194 305H323L273 310 337 314 225 315 300 321 245 324 285 328 216 331 288 336 252 340 277 345 219 348 240 351 187 350 210 343 202 337 249 335 182 329 221 324 192 320 236 311Z"/>
    <path fill="#{mid}" d="M480 277L402 312 345 322 455 325 371 330 307 347 434 339 480 349Z"/>
    <path fill="#{dark}" d="M0 280L79 307 156 319 80 320 23 331 66 335 122 357 219 366 97 371 0 404Z"/>
    <path fill="#{dark}" d="M480 312L403 351 317 367 240 395 155 399 61 413 0 426V480H480Z"/>
    <path fill="none" stroke="#{dark}" stroke-width="3" d="M88 101Q98 98 104 107Q107 96 118 96M121 85Q127 83 132 88Q136 81 141 81M137 116Q142 114 147 119Q150 113 156 112"/>
    </g>"##
    )
}
