use super::*;
use glass_sys::agenda;
#[derive(Default)]
pub(super) struct Agenda {
    pub items: Vec<agenda::Event>,
    sent: HashSet<(u64, i64)>,
}
impl Agenda {
    pub fn update(&mut self, items: Vec<agenda::Event>) {
        self.sent
            .retain(|k| items.iter().any(|x| (x.id, x.start) == *k));
        self.items = items;
    }
    // Gather only when a banner slot is available. Keep the full source IDs
    // until presentation succeeds, including identical reminder occurrences.
    pub fn pending(&self, at: i64) -> Vec<((u64, i64), bool, Card)> {
        self.items
            .iter()
            .filter(|x| {
                let delta = x.start - at;
                x.start > 0
                    && if x.reminder {
                        delta <= 0
                    } else {
                        (0..=600 * feed::SECOND).contains(&delta) && x.end > at
                    }
            })
            .filter(|x| !self.sent.contains(&(x.id, x.start)))
            .map(|x| {
                let title = if x.reminder { "Reminder" } else { "Meeting" };
                (
                    (x.id, x.start),
                    x.reminder,
                    std::sync::Arc::new(feed::Note {
                        id: Id(x.id as u32, x.start),
                        app: String::new(),
                        icon: None,
                        buttons: vec![],
                        name: title.into(),
                        title: x.title.clone(),
                        body: if x.reminder {
                            "Due now".into()
                        } else {
                            format!(
                                "Starts in {} min",
                                ((x.start - at) / feed::SECOND + 59) / 60
                            )
                        },
                    }),
                )
            })
            .collect()
    }
    pub fn acknowledge(&mut self, keys: impl IntoIterator<Item = (u64, i64)>) {
        self.sent.extend(keys);
    }
    #[cfg(test)]
    fn due(&mut self, at: i64) -> Vec<Card> {
        let pending = self.pending(at);
        self.acknowledge(pending.iter().map(|item| item.0));
        pending.into_iter().map(|item| item.2).collect()
    }
    pub fn upcoming(&self, at: i64) -> Option<&agenda::Event> {
        self.items
            .iter()
            .filter(|x| {
                x.start > 0
                    && (if x.reminder {
                        -60 * feed::SECOND..=0
                    } else {
                        -60 * feed::SECOND..=600 * feed::SECOND
                    })
                    .contains(&(x.start - at))
            })
            .min_by_key(|x| x.start)
    }
    pub fn next(&self, at: i64) -> Option<(u64, bool, bool)> {
        self.upcoming(at).map(|x| {
            (
                ((x.start - at).max(0) as u64).div_ceil(60 * feed::SECOND as u64),
                x.reminder,
                x.join.is_some(),
            )
        })
    }
    pub fn wait(&self, at: i64) -> Duration {
        self.items
            .iter()
            .flat_map(|e| {
                [
                    e.start - if e.reminder { 0 } else { 600 * feed::SECOND },
                    e.start,
                    e.start + 60 * feed::SECOND,
                ]
            })
            .filter(|x| *x > at)
            .map(|x| Duration::from_millis(((x - at) as u64).div_ceil(10000)))
            .min()
            .unwrap_or(Duration::from_secs(60))
    }
}
pub fn sample(at: i64) -> Vec<agenda::Event> {
    vec![
        agenda::Event {
            id: 1,
            title: "Weekly studio review".into(),
            start: at + 420 * feed::SECOND,
            end: at + 2400 * feed::SECOND,
            join: None,
            reminder: false,
        },
        agenda::Event {
            id: 2,
            title: "Water the plants".into(),
            start: at + 1200 * feed::SECOND,
            end: 0,
            join: None,
            reminder: true,
        },
    ]
}
fn widgets_x(width: u32) -> u32 {
    if width < 720 { 16 } else { width - 238 }
}
type Next = Option<(u64, bool, bool)>;
#[derive(Default)]
pub(super) struct Cue<'a> {
    pub surface: Option<Surface<'a>>,
    state: Option<(usize, Next, u16, u16, u32, u32)>,
}
fn tree(
    ui: &Ui,
    o: &Options,
    width: u32,
    count: usize,
    next: Next,
    time: (u16, u16),
) -> Result<Node> {
    let mut parts = vec![];
    let label = format!("{:02}:{:02}", time.0, time.1);
    let mut controls = vec![
        (14, 7, ui.symbol('\u{ea8f}', 16., WHITE)?.keyed(12)),
        (66, 6, text(ui, &label, 14., 52, WHITE)?.keyed(13)),
    ];
    let n = if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    };
    controls.push((
        32,
        6,
        rect(29, 20, if count > 0 { 0xffcf3450 } else { 0x28ffffff }, 10.)?
            .keyed(14)
            .with_children({
                let badge = text(ui, &n, 11., 25, WHITE)?;
                vec![((29 - badge.size().0) / 2, 2, badge.keyed(15))]
            })?,
    ));
    parts.push((
        widgets_x(width),
        0,
        glass(90, 32, 16)?.with_children(vec![(
            18,
            7,
            text(ui, "Widgets", 13., 66, WHITE)?.keyed(17),
        )])?,
    ));
    parts.push((width - 140, 0, glass(124, 32, 11)?.with_children(controls)?));
    if let Some((minutes, reminder, join)) = next {
        let mut item = crate::activities::Deck::upcoming(minutes, reminder);
        if join {
            item.label.push_str(" · Join")
        }
        let options = crate::activities::Options::from_values(&o.values);
        if width >= 524 && options.enabled(item.kind) {
            parts.push((
                (width - 228) / 2,
                0,
                crate::draw::agenda_pill(ui, &item, &options)?,
            ))
        }
    }
    Ok(Node::leaf(width, 32, Paint::Empty)?
        .transparent()
        .keyed(1)
        .with_children(parts)?)
}
impl<'a> Cue<'a> {
    pub fn invalidate(&mut self) {
        self.state = None;
    }
    pub fn update(
        &mut self,
        ui: &'a Ui,
        o: &Options,
        count: usize,
        next: Next,
        ring: bool,
    ) -> Result<()> {
        let t = preview::time();
        let display = preview::display();
        let state = (
            count,
            next,
            t.wHour,
            t.wMinute,
            display.width,
            display.percent,
        );
        if self.state == Some(state) && !ring {
            return Ok(());
        }
        let width = display.width;
        let n = tree(ui, o, width, count, next, (t.wHour, t.wMinute))?;
        if let Some(s) = &mut self.surface {
            s.host.animate_tree(n, o.motion("layout"))?
        } else {
            let mut host = ui.host(Kind::Bar, &n, 0, false)?;
            host.exclude_capture()?;
            host.place([0, display.preview_y(38)], 0., 0)?;
            self.surface = Some(Surface {
                host,
                input: Input::default(),
                keys: vec![11, 82, 16],
            });
        }
        let s = self.surface.as_mut().ok_or("cue")?;
        let mut hits = vec![
            (16, [widgets_x(width), 0, 90, 32]),
            (11, [width - 140, 0, 124, 32]),
        ];
        if s.host.layer(82).is_ok() {
            hits.push((82, [(width - 228) / 2, 0, 228, 32]))
        }
        s.host.regions(&hits)?;
        if ring {
            let m = o.motion("notification");
            s.host.swell(14, [1.22, 1.22], m)?;
            s.host.bell(12, m)?;
        }
        s.host.show_inactive()?;
        self.state = Some(state);
        Ok(())
    }
}
pub fn picture_test(ui: &Ui, o: &Options) -> Result<()> {
    picture(
        ui,
        "cue",
        &tree(ui, o, 680, 8, Some((5, false, false)), (10, 24))?,
    )
}
#[test]
fn boundaries() {
    let now = feed::now();
    let mut data = Agenda::default();
    data.update(sample(now));
    assert!(data.due(now - 181 * feed::SECOND).is_empty());
    assert_eq!(data.due(now - 180 * feed::SECOND).len(), 1);
    assert!(data.due(now).is_empty());
    assert_eq!(data.due(now + 1200 * feed::SECOND).len(), 1);
}
