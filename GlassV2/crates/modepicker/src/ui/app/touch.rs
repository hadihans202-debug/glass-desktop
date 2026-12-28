//! Pointing along the battery log's graph: a glass bead on the line, and what the log knows there.
use super::*;

impl App<'_> {
    /// The pointer is on `id` (or on nothing). Along one mode only the bead, its stem and the
    /// words move, 1:1 on the compositor; coming, going and another mode go through the page,
    /// which fades them.
    pub(super) fn touch(&mut self, id: Option<usize>) -> Result<()> {
        let at = self.panel.as_ref().and_then(|p| {
            let touch = p.frame.marks.touch.as_ref()?;
            (id == Some(touch.hit)).then(|| touch.along(p.input.position()[0]))
        });
        let was = std::mem::replace(&mut self.model.touch_at, at);
        if was == at {
            return Ok(());
        }
        let run = self.model.run().map(|r| r.1);
        if let (Some(was), Some(at), Some(run)) = (was, at, run)
            && panel::mode_at(run, was) == panel::mode_at(run, at)
        {
            let (ui, t, still) = (self.ui, self.theme(), self.motion);
            let Some(p) = self.panel.as_mut() else {
                return Ok(());
            };
            let Some(touch) = &p.frame.marks.touch else {
                return Ok(());
            };
            let now = panel::touched(ui, t, run, touch, at)?;
            let [x, y] = now.at.map(|v| (v as f32 * p.host.scale()).round());
            let middle = ((panel::BEAD_W / 2) as f32 * p.host.scale()).round();
            let done = (|| {
                p.host
                    .ease(panel::BEAD, "Offset.X", x, 0., Curve::Out, still)?;
                p.host
                    .ease(panel::BEAD, "Offset.Y", y, 0., Curve::Out, still)?;
                p.host
                    .ease(panel::STEM, "Offset.X", x + middle, 0., Curve::Out, still)?;
                p.host.replace(panel::BEAD, now.bead)?;
                p.host.replace(panel::STEM, now.stem)?;
                p.host.replace(panel::SAYS, now.says)
            })();
            // The page is on its way to another shape: it takes the place as it lays itself out.
            return done.or_else(|_| self.sync_panel());
        }
        self.redraw_panel()
    }
}
