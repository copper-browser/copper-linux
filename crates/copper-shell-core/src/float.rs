//! Float the video (Mac `Float.swift` `Isolate.on`, Ctrl+Shift+P, and on
//! its own when you leave a tab playing one; copper-browser/Copper#223).
//!
//! The Mac lifts the page into a little window of its own; the engines
//! here have the web's Picture-in-Picture, so the playing video goes there
//! instead. The video picked is the Mac's: the biggest one playing. On its
//! own (`strict`) only a video you can hear, at least 200 × 112, is taken:
//! a hero background plays muted, a film doesn't.

/// What [`script`] answers: the video is out.
pub const FLOATING: &str = "floating";

/// An expression (a promise; evaluate it as a user's gesture, which
/// Picture-in-Picture needs) answering [`FLOATING`], `"landed"` (one
/// already out, put back: by hand only; on its own one already out is
/// left be), or `"none"`.
pub fn script(strict: bool) -> String {
    format!(
        r#"(async function () {{
  var strict = {strict};
  if (document.pictureInPictureElement) {{
    if (strict) return 'none';
    await document.exitPictureInPicture();
    return 'landed';
  }}
  var videos = document.querySelectorAll('video');
  var best = null, area = 0;
  for (var i = 0; i < videos.length; i++) {{
    var v = videos[i];
    if (v.paused || v.ended || v.readyState < 2) continue;
    var box = v.getBoundingClientRect();
    if (strict && (v.muted || v.volume === 0 || box.width < 200 || box.height < 112)) continue;
    if (box.width * box.height >= area) {{ area = box.width * box.height; best = v; }}
  }}
  if (!best || !document.pictureInPictureEnabled || best.disablePictureInPicture) return 'none';
  try {{ await best.requestPictureInPicture(); }} catch (e) {{ return 'none'; }}
  return 'floating';
}})()"#
    )
}

/// Put a video floated on its own back (coming back to its tab).
pub const LAND: &str = "(async function () { if (document.pictureInPictureElement) await document.exitPictureInPicture(); return 'landed'; })()";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_on_its_own_takes_only_a_video_you_can_hear() {
        assert!(script(true).contains("var strict = true;"));
        assert!(script(false).contains("var strict = false;"));
        assert!(script(true).contains("v.muted || v.volume === 0"));
        assert!(script(false).contains("requestPictureInPicture()"));
    }
}
