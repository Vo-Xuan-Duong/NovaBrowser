//! Small native stroke icon registry. Geometry adapted from the existing
//! Lucide SVG registry in nova-desktop/ui/icons.js (ISC / Feather MIT).
//! See ../../nova-desktop/ui/LUCIDE_LICENSE. No font, SVG engine or CDN.
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::{HDC, CreatePen, PS_SOLID, SelectObject, DeleteObject, Polyline};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon { Back, Forward, Reload, Home, Plus, Close, Bookmark, BookmarkCheck, History, Settings, Search, Check, Trash, Globe }

type Path = &'static [(f32,f32)];
fn paths(icon: Icon) -> &'static [Path] {
    match icon {
        Icon::Back => &[&[(12.,19.),(5.,12.),(12.,5.)], &[(19.,12.),(5.,12.)]],
        Icon::Forward => &[&[(5.,12.),(19.,12.)], &[(12.,5.),(19.,12.),(12.,19.)]],
        // Curved SVG strokes are sampled into short line segments for GDI.
        Icon::Reload => &[&[(21.,12.),(20.3,15.5),(18.4,18.4),(15.5,20.3),(12.,21.),(8.5,20.3),(5.6,18.4),(3.7,15.5),(3.,12.),(3.7,8.5),(5.6,5.6),(8.5,3.7),(12.,3.),(15.5,3.7),(18.7,5.8),(21.,8.)], &[(21.,3.),(21.,8.),(16.,8.)]],
        Icon::Home => &[&[(15.,21.),(15.,13.),(14.,12.),(10.,12.),(9.,13.),(9.,21.)], &[(3.,10.),(12.,2.5),(21.,10.),(21.,19.),(20.4,20.4),(19.,21.),(5.,21.),(3.6,20.4),(3.,19.),(3.,10.)]],
        Icon::Plus => &[&[(5.,12.),(19.,12.)],&[(12.,5.),(12.,19.)]],
        Icon::Close => &[&[(18.,6.),(6.,18.)],&[(6.,6.),(18.,18.)]],
        Icon::Bookmark => &[&[(17.,3.),(19.,5.),(19.,20.),(18.,20.9),(12.,17.4),(6.,20.9),(5.,20.),(5.,5.),(7.,3.),(17.,3.)]],
        Icon::BookmarkCheck => &[&[(17.,3.),(19.,5.),(19.,20.),(18.,20.9),(12.,17.4),(6.,20.9),(5.,20.),(5.,5.),(7.,3.),(17.,3.)],&[(9.,10.),(11.,12.),(15.,8.)]],
        Icon::History => &[CIRCLE,&[(12.,6.),(12.,12.),(16.,14.)]],
        Icon::Settings => &[&[(14.,17.),(5.,17.)],&[(19.,7.),(10.,7.)],&[(17.,14.),(19.1,14.9),(20.,17.),(19.1,19.1),(17.,20.),(14.9,19.1),(14.,17.),(14.9,14.9),(17.,14.)],&[(7.,4.),(9.1,4.9),(10.,7.),(9.1,9.1),(7.,10.),(4.9,9.1),(4.,7.),(4.9,4.9),(7.,4.)]],
        Icon::Search => &[&[(21.,21.),(16.66,16.66)],&[(11.,3.),(14.,3.6),(16.7,5.3),(18.4,8.),(19.,11.),(18.4,14.),(16.7,16.7),(14.,18.4),(11.,19.),(8.,18.4),(5.3,16.7),(3.6,14.),(3.,11.),(3.6,8.),(5.3,5.3),(8.,3.6),(11.,3.)]],
        Icon::Check => &[&[(20.,6.),(9.,17.),(4.,12.)]],
        Icon::Trash => &[&[(10.,11.),(10.,17.)],&[(14.,11.),(14.,17.)],&[(19.,6.),(19.,20.),(17.,22.),(7.,22.),(5.,20.),(5.,6.)],&[(3.,6.),(21.,6.)],&[(8.,6.),(8.,4.),(10.,2.),(14.,2.),(16.,4.),(16.,6.)]],
        Icon::Globe => &[CIRCLE,&[(12.,2.),(9.,6.),(8.,12.),(9.,18.),(12.,22.),(15.,18.),(16.,12.),(15.,6.),(12.,2.)],&[(2.,12.),(22.,12.)]],
    }
}
const CIRCLE: Path = &[(12.,2.),(15.8,2.8),(19.1,4.9),(21.2,8.2),(22.,12.),(21.2,15.8),(19.1,19.1),(15.8,21.2),(12.,22.),(8.2,21.2),(4.9,19.1),(2.8,15.8),(2.,12.),(2.8,8.2),(4.9,4.9),(8.2,2.8),(12.,2.)];

pub unsafe fn draw(dc: HDC, icon: Icon, x: i32, y: i32, size: i32, color: u32) {
    if size < 8 { return; }
    let pen = CreatePen(PS_SOLID, (size as f32 / 12.).round().max(1.) as i32, color);
    if pen.is_null() { return; }
    let old = SelectObject(dc, pen);
    if !old.is_null() {
        for path in paths(icon) {
            let mut points = [POINT { x: 0, y: 0 }; 32];
            if path.len() > points.len() { continue; }
            for (point, &(px,py)) in points.iter_mut().zip(path.iter()) {
                *point = POINT { x: x + (px * size as f32 / 24.).round() as i32,
                    y: y + (py * size as f32 / 24.).round() as i32 };
            }
            Polyline(dc, points.as_ptr(), path.len() as i32);
        }
        SelectObject(dc, old);
    }
    DeleteObject(pen);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stroke_paths_stay_inside_lucide_viewbox() {
        for icon in [Icon::Back,Icon::Forward,Icon::Reload,Icon::Home,Icon::Plus,Icon::Close,Icon::Bookmark,Icon::BookmarkCheck,Icon::History,Icon::Settings,Icon::Search,Icon::Check,Icon::Trash,Icon::Globe] {
            for path in paths(icon) {
                assert!((2..=32).contains(&path.len()));
                assert!(path.iter().all(|&(x,y)| (0. ..=24.).contains(&x) && (0. ..=24.).contains(&y)));
            }
        }
    }
}
