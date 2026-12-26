use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

use crate::model::Provider;

/// The interface font and the code font, both under the SIL Open Font License.
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Inter.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/GeistMono.ttf")),
    ]
}

pub const PNG_MU_LOGO: &[u8] = include_bytes!("../../assets/mu-logo.png");

// Exact dual-layer vector trace of the user's black-cat μ logo (64x64 viewBox).
// Layer 1: Bone-white (#F3F2EE) μ + negative-space black cat silhouette outline.
pub const SVG_MU_BODY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="none">
  <path d="M9.8 9.2V59.2" stroke="currentColor" stroke-width="6.4" stroke-linecap="round"/>
  <path d="M12.2 35.8C15.2 42.4 20.4 45.2 26.2 44.4C33.4 43.4 37.8 37.8 38.2 29.2L38.4 17.5C38.5 13.0 39.2 9.4 40.2 5.4L44.8 10.6L49.8 5.4L51.5 11.4L56.4 15.2L54.4 19.6L49.2 21.0C47.8 21.5 47.2 22.8 47.2 24.8V38.2" stroke="currentColor" stroke-width="5.6" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

// Layer 2: Single luminous coral pink-red (#FC7345) cat eye dot.
pub const SVG_MU_EYE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" fill="currentColor">
  <circle cx="49.5" cy="15.4" r="2.3"/>
</svg>"##;

pub const SVG_ANTHROPIC: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M8 1.5V14.5M1.5 8H14.5M3.4 3.4L12.6 12.6M12.6 3.4L3.4 12.6" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>
</svg>"##;

pub const SVG_GOOGLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M8 1.2C8.35 5.1 10.9 7.65 14.8 8C10.9 8.35 8.35 10.9 8 14.8C7.65 10.9 5.1 8.35 1.2 8C5.1 7.65 7.65 5.1 8 1.2Z"/>
</svg>"##;

pub const SVG_OPENAI: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z"/>
</svg>"##;

pub const SVG_XAI: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">
  <path d="M3 8.2 12.2 21.5H16.3L7.1 8.2ZM7.1 15.6 3 21.5H7.1L9.1 18.5ZM16.9 2.5 9.9 12.7 11.9 15.7 21 2.5ZM17.6 9.4V21.5H21V4.5Z"/>
</svg>"##;

pub const SVG_BOLT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M9.2 1.5L3.5 9H8L6.8 14.5L12.5 7H8L9.2 1.5Z"/>
</svg>"##;

pub const SVG_SIDEBAR: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <rect x="2" y="2.5" width="12" height="11" rx="1.6" stroke="currentColor" stroke-width="1.4"/>
  <line x1="6" y1="2.5" x2="6" y2="13.5" stroke="currentColor" stroke-width="1.4"/>
</svg>"##;

pub const SVG_SETTINGS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none">
  <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"/>
  <circle cx="12" cy="12" r="3" stroke="currentColor" stroke-width="1.85"/>
</svg>"##;

pub const SVG_SEARCH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <circle cx="7" cy="7" r="4.5" stroke="currentColor" stroke-width="1.5"/>
  <line x1="10.4" y1="10.4" x2="14" y2="14" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
</svg>"##;

pub const SVG_PAUSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <path d="M4 2.5h2.8v11H4zM9.2 2.5H12v11H9.2z"/>
</svg>"##;

pub const SVG_VOLUME: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M2.5 6H5L8.5 3V13L5 10H2.5Z" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="M11 5.8a3.2 3.2 0 0 1 0 4.4M12.8 4a5.8 5.8 0 0 1 0 8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_MUTED: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M2.5 6H5L8.5 3V13L5 10H2.5Z" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="M11 6l3.5 4M14.5 6L11 10" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_EXPAND: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M9.5 2.5h4v4M13.5 2.5L9 7M6.5 13.5h-4v-4M2.5 13.5L7 9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_CHEVRON_LEFT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M10 3.5L5.5 8L10 12.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_PLAY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <polygon points="4,2.2 13.8,8 4,13.8"/>
</svg>"##;

pub const SVG_CHEVRON_RIGHT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M6 4L10 8L6 12" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_CHEVRON_DOWN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M4 6L8 10L12 6" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_FOLDER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M2 4.2C2 3.54 2.54 3 3.2 3H6.2L7.5 4.4H12.8C13.46 4.4 14 4.94 14 5.6V11.8C14 12.46 13.46 13 12.8 13H3.2C2.54 13 2 12.46 2 11.8V4.2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_PENCIL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M10.4 3.1C11 2.5 11.9 2.5 12.5 3.1L12.9 3.5C13.5 4.1 13.5 5 12.9 5.6L6 12.5L2.8 13.2L3.5 10L10.4 3.1Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>
  <path d="M9.2 4.3L11.7 6.8" stroke="currentColor" stroke-width="1.35"/>
</svg>"##;

pub const SVG_ARCHIVE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <rect x="2" y="2.8" width="12" height="3.2" rx="0.9" stroke="currentColor" stroke-width="1.35"/>
  <path d="M3.2 6V12.2C3.2 12.75 3.65 13.2 4.2 13.2H11.8C12.35 13.2 12.8 12.75 12.8 12.2V6M6.6 8.7H9.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>
</svg>"##;

pub const SVG_UNARCHIVE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <rect x="2" y="2.8" width="12" height="3.2" rx="0.9" stroke="currentColor" stroke-width="1.35"/>
  <path d="M3.2 6V12.2C3.2 12.75 3.65 13.2 4.2 13.2H5.4M12.8 6V12.2C12.8 12.75 12.35 13.2 11.8 13.2H10.6M8 13.2V8.6M6.2 10.3L8 8.5L9.8 10.3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_COMPOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M12.5 8.5V12.5C12.5 13.05 12.05 13.5 11.5 13.5H3.5C2.95 13.5 2.5 13.05 2.5 12.5V4.5C2.5 3.95 2.95 3.5 3.5 3.5H7.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>
  <path d="M11.8 2.2L13.8 4.2L8.4 9.6L6 10L6.4 7.6L11.8 2.2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_BRANCH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <circle cx="4.5" cy="3.5" r="1.5" stroke="currentColor" stroke-width="1.35"/>
  <circle cx="4.5" cy="12.5" r="1.5" stroke="currentColor" stroke-width="1.35"/>
  <circle cx="11.5" cy="5.5" r="1.5" stroke="currentColor" stroke-width="1.35"/>
  <path d="M4.5 5V11M11.5 7C11.5 9.2 9.5 10 6 10H4.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>
</svg>"##;

pub const SVG_PALETTE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.35"/>
  <circle cx="8" cy="8" r="1.6" fill="currentColor"/>
</svg>"##;

pub const SVG_ARROW_UP: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M8 12.5V3.5M4 7.5L8 3.5L12 7.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_STOP: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor">
  <rect x="4.5" y="4.5" width="7" height="7" rx="1.4"/>
</svg>"##;

pub const SVG_UPDATE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.35"/>
  <path d="M8 10.8V5.2M5.7 7.5L8 5.2L10.3 7.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_TERMINAL: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <rect x="1.8" y="2.5" width="12.4" height="11" rx="2" stroke="currentColor" stroke-width="1.35"/>
  <path d="M4.6 6.2L6.8 8.2L4.6 10.2M8.4 10.2H11.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_IMAGE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <rect x="2" y="2.8" width="12" height="10.4" rx="1.8" stroke="currentColor" stroke-width="1.35"/>
  <circle cx="5.6" cy="6.1" r="1.1" fill="currentColor"/>
  <path d="M2.6 11.4L6.2 8.2L8.9 10.6L10.8 8.9L13.4 11.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_REVERT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M4.5 6H10C11.93 6 13.5 7.57 13.5 9.5C13.5 11.43 11.93 13 10 13H6.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>
  <path d="M6.8 3.5L4.2 6L6.8 8.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_BROWSER: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <circle cx="8" cy="8" r="5.8" stroke="currentColor" stroke-width="1.35"/>
  <ellipse cx="8" cy="8" rx="2.6" ry="5.8" stroke="currentColor" stroke-width="1.2"/>
  <line x1="2.3" y1="8" x2="13.7" y2="8" stroke="currentColor" stroke-width="1.2"/>
</svg>"##;

pub const SVG_MIC: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <rect x="5.8" y="2" width="4.4" height="7" rx="2.2" stroke="currentColor" stroke-width="1.35"/>
  <path d="M3.5 7.5C3.5 10 5.5 11.8 8 11.8C10.5 11.8 12.5 10 12.5 7.5M8 11.8V14.2M5.8 14.2H10.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>
</svg>"##;

pub const SVG_FILES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M3 2.8H8.6L11.8 6V13.2H3V2.8Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>
  <path d="M8.5 2.8V6H11.8M5.2 8.6H9.6M5.2 10.8H8.2" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>
</svg>"##;

pub const SVG_ATTACH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M11.6 6.2L6.6 11.2C5.7 12.1 4.2 12.1 3.3 11.2C2.4 10.3 2.4 8.8 3.3 7.9L8.9 2.3C10.2 1 12.3 1 13.6 2.3C14.9 3.6 14.9 5.7 13.6 7L8 12.6C7.1 13.5 5.6 13.5 4.7 12.6" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_PLUS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M8 3.2V12.8M3.2 8H12.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
</svg>"##;

pub const SVG_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M4.4 4.4L11.6 11.6M11.6 4.4L4.4 11.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
</svg>"##;

pub const SVG_TRASH: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M3 4.5H13M5.8 4.5V3.2C5.8 2.8 6.1 2.5 6.5 2.5H9.5C9.9 2.5 10.2 2.8 10.2 3.2V4.5M4.4 4.5L5 12.6C5 13.1 5.4 13.5 5.9 13.5H10.1C10.6 13.5 11 13.1 11 12.6L11.6 4.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_TOOLS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <rect x="2.2" y="2.2" width="4.6" height="4.6" rx="1.2" stroke="currentColor" stroke-width="1.35"/>
  <rect x="9.2" y="2.2" width="4.6" height="4.6" rx="1.2" stroke="currentColor" stroke-width="1.35"/>
  <rect x="2.2" y="9.2" width="4.6" height="4.6" rx="1.2" stroke="currentColor" stroke-width="1.35"/>
  <rect x="9.2" y="9.2" width="4.6" height="4.6" rx="1.2" stroke="currentColor" stroke-width="1.35"/>
</svg>"##;

pub const SVG_COPY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" stroke="currentColor" stroke-width="1.3"/>
  <path d="M10.5 5.5V3.8C10.5 3.1 9.9 2.5 9.2 2.5H3.8C3.1 2.5 2.5 3.1 2.5 3.8V9.2C2.5 9.9 3.1 10.5 3.8 10.5H5.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>
</svg>"##;

pub const SVG_CHECK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M3.2 8.4L6.4 11.6L12.8 4.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_ARROW_DOWN: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M8 3.5V12.5M4 8.5L8 12.5L12 8.5" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_CHAT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M4.5 3H11.5C12.6 3 13.5 3.9 13.5 5V9C13.5 10.1 12.6 11 11.5 11H8L4.9 13.4V11H4.5C3.4 11 2.5 10.1 2.5 9V5C2.5 3.9 3.4 3 4.5 3Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_CODE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M4.9 4.9L1.8 8L4.9 11.1M11.1 4.9L14.2 8L11.1 11.1M9.3 3.6L6.7 12.4" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_SLIDERS: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M2 4.5H8.4M12.6 4.5H14M2 11.5H3.4M7.6 11.5H14" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>
  <circle cx="10.5" cy="4.5" r="1.9" stroke="currentColor" stroke-width="1.35"/>
  <circle cx="5.5" cy="11.5" r="1.9" stroke="currentColor" stroke-width="1.35"/>
</svg>"##;

pub const SVG_PLUG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M5.8 1.9V5M10.2 1.9V5M3.9 5H12.1V7.4C12.1 9.6 10.4 11.2 8 11.2C5.6 11.2 3.9 9.6 3.9 7.4V5ZM8 11.2V14.1" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

pub const SVG_REPLY: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none">
  <path d="M6.2 4L2.8 7.4L6.2 10.8" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="M3.2 7.4H9.4C11.6 7.4 13.2 9 13.2 11.2V12.5" stroke="currentColor" stroke-width="1.45" stroke-linecap="round"/>
</svg>"##;

pub fn provider_svg_path(provider: Provider) -> &'static str {
    match provider {
        Provider::Anthropic => "providers/anthropic.svg",
        Provider::Google => "providers/google.svg",
        Provider::OpenAI => "providers/openai.svg",
        Provider::XAi => "providers/xai.svg",
    }
}

pub struct MuAssets;

// The kit brings these only on request.
gpui_kit::assets::icon_assets!(MoreIcons, [Component, Crosshair, Layers, LockOpen, Lock, MessagesSquare, RotateCcw, SlidersHorizontal, SwatchBook, Type, WandSparkles, Wind, X]);

impl AssetSource for MuAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let embedded: Option<&'static [u8]> = match path {
            "icons/mu-logo.png" => Some(PNG_MU_LOGO),
            "icons/mu-body.svg" => Some(SVG_MU_BODY),
            "icons/mu-eye.svg" => Some(SVG_MU_EYE),
            "providers/anthropic.svg" => Some(SVG_ANTHROPIC),
            "providers/google.svg" => Some(SVG_GOOGLE),
            "providers/openai.svg" => Some(SVG_OPENAI),
            "providers/xai.svg" => Some(SVG_XAI),
            "icons/bolt.svg" => Some(SVG_BOLT),
            "icons/sidebar.svg" => Some(SVG_SIDEBAR),
            "icons/settings.svg" => Some(SVG_SETTINGS),
            "icons/search.svg" => Some(SVG_SEARCH),
            "icons/play.svg" => Some(SVG_PLAY),
            "icons/pause.svg" => Some(SVG_PAUSE),
            "icons/volume.svg" => Some(SVG_VOLUME),
            "icons/muted.svg" => Some(SVG_MUTED),
            "icons/expand.svg" => Some(SVG_EXPAND),
            "icons/chevron-left.svg" => Some(SVG_CHEVRON_LEFT),
            "icons/chevron-right.svg" => Some(SVG_CHEVRON_RIGHT),
            "icons/chevron-down.svg" => Some(SVG_CHEVRON_DOWN),
            "icons/folder.svg" => Some(SVG_FOLDER),
            "icons/compose.svg" => Some(SVG_COMPOSE),
            "icons/pencil.svg" => Some(SVG_PENCIL),
            "icons/archive.svg" => Some(SVG_ARCHIVE),
            "icons/unarchive.svg" => Some(SVG_UNARCHIVE),
            "icons/branch.svg" => Some(SVG_BRANCH),
            "icons/palette.svg" => Some(SVG_PALETTE),
            "icons/arrow-up.svg" => Some(SVG_ARROW_UP),
            "icons/stop.svg" => Some(SVG_STOP),
            "icons/update.svg" => Some(SVG_UPDATE),
            "icons/terminal.svg" => Some(SVG_TERMINAL),
            "icons/image.svg" => Some(SVG_IMAGE),
            "icons/revert.svg" => Some(SVG_REVERT),
            "icons/browser.svg" => Some(SVG_BROWSER),
            "icons/mic.svg" => Some(SVG_MIC),
            "icons/files.svg" => Some(SVG_FILES),
            "icons/attach.svg" => Some(SVG_ATTACH),
            "icons/plus.svg" => Some(SVG_PLUS),
            "icons/close.svg" => Some(SVG_CLOSE),
            "icons/trash.svg" => Some(SVG_TRASH),
            "icons/tools.svg" => Some(SVG_TOOLS),
            "icons/copy.svg" => Some(SVG_COPY),
            "icons/check.svg" => Some(SVG_CHECK),
            "icons/arrow-down.svg" => Some(SVG_ARROW_DOWN),
            "icons/reply.svg" => Some(SVG_REPLY),
            "icons/chat.svg" => Some(SVG_CHAT),
            "icons/code.svg" => Some(SVG_CODE),
            "icons/plug.svg" => Some(SVG_PLUG),
            "icons/sliders.svg" => Some(SVG_SLIDERS),
            _ => None,
        };
        if let Some(bytes) = embedded {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(more) = MoreIcons.load(path)? {
            return Ok(Some(more));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = gpui_kit::assets::Assets.list(path)?;
        let custom = [
            "icons/mu-logo.png",
            "icons/mu-body.svg",
            "icons/mu-eye.svg",
            "providers/anthropic.svg",
            "providers/google.svg",
            "providers/openai.svg",
            "providers/xai.svg",
            "icons/bolt.svg",
            "icons/sidebar.svg",
            "icons/settings.svg",
            "icons/search.svg",
            "icons/play.svg",
            "icons/pause.svg",
            "icons/volume.svg",
            "icons/muted.svg",
            "icons/expand.svg",
            "icons/chevron-left.svg",
            "icons/chevron-right.svg",
            "icons/chevron-down.svg",
            "icons/folder.svg",
            "icons/compose.svg",
            "icons/chat.svg",
            "icons/code.svg",
            "icons/plug.svg",
            "icons/sliders.svg",
            "icons/branch.svg",
            "icons/palette.svg",
            "icons/arrow-up.svg",
            "icons/stop.svg",
            "icons/update.svg",
            "icons/terminal.svg",
            "icons/image.svg",
            "icons/revert.svg",
        ];
        for c in custom {
            if c.starts_with(path) {
                items.push(SharedString::from(c));
            }
        }
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    /// An icon that is not embedded is drawn as nothing, without a word.
    #[test]
    fn the_studio_has_its_icons() {
        use gpui_kit::AssetSource as _;
        for src in [include_str!("app/studio.rs"), include_str!("app/studio/pages.rs"), include_str!("app/studio/parts.rs")] {
            for part in src.split("\"icons/").skip(1) {
                let path = format!("icons/{}", part.split('"').next().unwrap());
                assert!(super::MuAssets.load(&path).unwrap().is_some(), "{path}");
            }
        }
    }
}
