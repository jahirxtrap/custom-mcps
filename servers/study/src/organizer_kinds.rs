use std::f64::consts::TAU;

use crate::draw::{Rgb, tint};
use crate::organizer::{
    Align, Anchor, Area, BODY, Board, Entry, Form, HEAD, Ink, LEFT, MIDDLE, PAD, Para, Spec, TOP_LEFT, Tone,
};

type Draw = fn(&mut Board, &Spec, Area);

pub const KINDS: &[(&str, usize, usize, Draw)] = &[
    ("map", 2, 6, map),
    ("radial", 2, 10, radial),
    ("tree", 2, 8, tree),
    ("bracket", 2, 8, bracket),
    ("fishbone", 2, 8, fishbone),
    ("cause_effect", 1, 6, cause_effect),
    ("sequence", 2, 10, sequence),
    ("steps", 2, 6, steps),
    ("timeline", 2, 8, timeline),
    ("cycle", 3, 8, cycle),
    ("cards", 2, 12, cards),
    ("honeycomb", 2, 10, honeycomb),
    ("pyramid", 2, 7, pyramid),
    ("funnel", 2, 7, funnel),
    ("target", 2, 6, target),
    ("venn", 2, 3, venn),
    ("versus", 2, 2, versus),
    ("balance", 2, 2, balance),
    ("quadrants", 4, 4, quadrants),
    ("temple", 2, 6, temple),
    ("figures", 2, 8, figures),
];
const GAP: f64 = 0.14;
const BAR: f64 = 0.07;
const CENTER: (f64, f64) = (28.0, 12.0);
const SMALL: (f64, f64) = (20.0, 10.0);
const AXIS: f64 = 14.0;
const HEXAGON: f64 = 1.15;

struct Fitted {
    head: f64,
    head_h: f64,
    body: f64,
    body_h: f64,
}

impl Fitted {
    fn total(&self) -> f64 {
        self.head_h + self.body_h
    }
}

pub fn draw_kind(board: &mut Board, spec: &Spec, area: Area) {
    if let Some((.., draw)) = KINDS.iter().find(|(name, ..)| *name == spec.kind) {
        draw(board, spec, area);
    }
}

fn labels(items: &[Entry], numbers: bool) -> Vec<Vec<Para>> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let text = if numbers {
                format!("{}.\u{a0}{}", index + 1, item.label)
            } else {
                item.label.clone()
            };
            vec![Para::bold(&text)]
        })
        .collect()
}

fn slices(groups: &[Vec<Para>]) -> Vec<&[Para]> {
    groups.iter().map(Vec::as_slice).collect()
}

fn bodies(items: &[Entry]) -> Vec<Vec<Para>> {
    items.iter().map(|item| item.body.clone()).collect()
}

fn whole(board: &Board, items: &[Entry], start: usize) -> Vec<Vec<Para>> {
    titled(board, items, start, |color| tint(color, 0.9))
}

fn open(board: &Board, items: &[Entry]) -> Vec<Vec<Para>> {
    titled(board, items, 0, |_| board.ground())
}

fn titled(board: &Board, items: &[Entry], start: usize, on: impl Fn(Rgb) -> Rgb) -> Vec<Vec<Para>> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let color = board.base(start + index, item.color);
            let mut paras = Vec::new();
            if !item.label.is_empty() {
                paras.push(Para::bold(&item.label).colored(board.deep(color, on(color))));
            }
            paras.extend(item.body.iter().cloned());
            paras
        })
        .collect()
}

fn fit_panels(board: &mut Board, heads: &[Vec<Para>], texts: &[Vec<Para>], width: f64, height: f64) -> Fitted {
    let inner = width - 2.0 * PAD;
    let some = texts.iter().any(|text| !text.is_empty());
    let share = if some { 0.4 } else { 0.9 };
    let head = board.fit(&slices(heads), (inner, (height * share).min(1.3)), HEAD, "the heading");
    let head_h = (board.tallest(&slices(heads), inner, head) + 0.2).max(0.5).min(height);
    if !some {
        return Fitted {
            head,
            head_h,
            body: BODY.1,
            body_h: 0.0,
        };
    }
    let room = height - head_h;
    let body = board.fit(&slices(texts), (inner, room - 0.24), board.under(head), "the text");
    let body_h = (board.tallest(&slices(texts), inner, body) + 0.28).max(0.6).min(room);
    Fitted {
        head,
        head_h,
        body,
        body_h,
    }
}

fn panel(
    board: &mut Board,
    (k, item): (usize, &Entry),
    (x, y, width): (f64, f64, f64),
    fitted: &Fitted,
    head: Vec<Para>,
) {
    let color = board.base(k, item.color);
    let (top, bottom) = (board.head(color), board.body(color));
    let text = item.body.clone();
    board.grouped(|board| {
        let at = Area::new(x, y, width, fitted.head_h);
        board.cell(Form::Rect, at, &top, head, fitted.head, MIDDLE);
        if fitted.body_h > 0.0 {
            let at = Area::new(x, y + fitted.head_h, width, fitted.body_h);
            board.cell(Form::Rect, at, &bottom, text, fitted.body, TOP_LEFT);
        }
    });
}

fn core(board: &mut Board, text: &str, at: Area, form: Form) {
    let tone = board.core();
    let round = matches!(form, Form::Ellipse);
    let frame = if round {
        at.inset(at.w * 0.09, at.h * 0.2)
    } else {
        at.inset(PAD, 0.06)
    };
    let paras = vec![Para::bold(text)];
    let size = board.fit(&[&paras], (frame.w, frame.h), CENTER, "the center");
    board.grouped(|board| {
        board.piece(form, at, tone.ink, None);
        board.write(frame, paras, size, tone.text, MIDDLE);
    });
}

fn barred(board: &mut Board, (k, item): (usize, &Entry), at: Area, paras: Vec<Para>, size: f64, bar_left: bool) {
    let color = board.base(k, item.color);
    let tone = board.body(color);
    let (bar, inner) = if bar_left {
        (at.x, at.x + BAR)
    } else {
        (at.right() - BAR, at.x)
    };
    board.grouped(|board| {
        let inside = Area::new(inner, at.y, at.w - BAR, at.h);
        board.cell(Form::Rect, inside, &tone, paras, size, LEFT);
        board.piece(Form::Rect, Area::new(bar, at.y, BAR, at.h), Ink::filled(color), None);
    });
}

fn fit_rows(
    board: &mut Board,
    rows: &[Vec<(Vec<Para>, f64)>],
    height: f64,
    gap: f64,
    sizes: (f64, f64),
) -> (f64, Vec<f64>) {
    let needed = |board: &Board, size: f64| -> Vec<f64> {
        rows.iter()
            .map(|row| {
                let tall = row
                    .iter()
                    .map(|(paras, width)| board.height(paras, *width, size))
                    .fold(0.0, f64::max);
                tall + 0.2
            })
            .collect()
    };
    let room = height - gap * (rows.len() - 1) as f64;
    let narrow = |board: &Board, size: f64| {
        rows.iter()
            .flatten()
            .any(|(paras, width)| !board.words_fit(paras, *width, size))
    };
    let mut size = board.largest(sizes);
    let mut heights = needed(board, size);
    while size > sizes.1 && (heights.iter().sum::<f64>() > room || narrow(board, size)) {
        size -= 0.5;
        heights = needed(board, size);
    }
    let total: f64 = heights.iter().sum();
    if total > room + 0.02 {
        board.warnings.push(format!(
            "the rows do not fit even at {size} pt: shorten the text, use fewer items or split the slide"
        ));
        heights.iter_mut().for_each(|tall| *tall *= room / total);
    } else {
        let extra = ((room - total) / rows.len() as f64).min(0.4);
        heights.iter_mut().for_each(|tall| *tall += extra);
    }
    (size, heights)
}

fn starts(heights: &[f64], gap: f64, area: Area) -> Vec<f64> {
    let total: f64 = heights.iter().sum::<f64>() + gap * (heights.len() - 1) as f64;
    let mut y = area.y + (area.h - total) / 2.0;
    heights
        .iter()
        .map(|tall| {
            let at = y;
            y += tall + gap;
            at
        })
        .collect()
}

fn map(board: &mut Board, spec: &Spec, area: Area) {
    let widest = (area.w * 0.7).min(6.4);
    let root = vec![Para::bold(&spec.center)];
    let size = board.fit(&[&root], (widest - 0.5, 0.9), CENTER, "the center");
    let width = (board.width(&spec.center, true, size) + 0.7).clamp(2.2, widest);
    let root_h = board.height(&root, width - 0.5, size) + 0.28;
    let (drop, count) = (0.46, spec.items.len());
    let across = (area.w - GAP * (count - 1) as f64) / count as f64;
    let heads = labels(&spec.items, false);
    let fitted = fit_panels(board, &heads, &bodies(&spec.items), across, area.h - root_h - drop);
    let top = area.y + (area.h - root_h - drop - fitted.total()) / 2.0;
    let (middle, bus, below) = (area.center().0, top + root_h + drop * 0.5, top + root_h + drop);
    let centers: Vec<f64> = (0..count)
        .map(|k| area.x + across / 2.0 + k as f64 * (across + GAP))
        .collect();
    let wire = board.wire();
    board.line(&[(middle, top + root_h), (middle, bus)], wire, 1.75, false);
    board.line(&[(centers[0], bus), (centers[count - 1], bus)], wire, 1.75, false);
    for center in &centers {
        board.line(&[(*center, bus), (*center, below)], wire, 1.75, false);
    }
    let at = Area::new(middle - width / 2.0, top, width, root_h);
    let tone = board.core();
    board.cell(Form::Round(0.12), at, &tone, root, size, MIDDLE);
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        panel(
            board,
            (k, item),
            (centers[k] - across / 2.0, below, across),
            &fitted,
            head,
        );
    }
}

fn radial(board: &mut Board, spec: &Spec, area: Area) {
    let ring = (area.w * 0.24).min(area.h * 0.5).min(2.4);
    let side = (area.w - ring - 0.9) / 2.0;
    let half = spec.items.len().div_ceil(2);
    let texts = whole(board, &spec.items, 0);
    let room = (area.h - GAP * (half - 1) as f64) / half as f64;
    let inner = side - 2.0 * PAD - BAR;
    let size = board.fit(&slices(&texts), (inner, room - 0.16), BODY, "the text");
    let tall = (board.tallest(&slices(&texts), inner, size) + 0.24).min(room);
    let (cx, cy) = area.center();
    let mut spots = Vec::new();
    for (k, item) in spec.items.iter().enumerate() {
        let left = k < half;
        let (row, rows) = if left {
            (k, half)
        } else {
            (k - half, spec.items.len() - half)
        };
        let top = cy - (rows as f64 * tall + GAP * (rows - 1) as f64) / 2.0 + row as f64 * (tall + GAP);
        let x = if left { area.x } else { area.right() - side };
        let at = Area::new(x, top, side, tall);
        let edge = if left { at.right() } else { at.x };
        let wire = tint(board.base(k, item.color), 0.25);
        board.line(&[(cx, cy), (edge, at.center().1)], wire, 2.0, false);
        spots.push((at, left));
    }
    for (k, ((item, text), (at, left))) in spec.items.iter().zip(texts).zip(spots).enumerate() {
        barred(board, (k, item), at, text, size, !left);
    }
    core(board, &spec.center, Area::around((cx, cy), ring, ring), Form::Ellipse);
}

fn tree(board: &mut Board, spec: &Spec, area: Area) {
    let leaves = spec.items.iter().any(|item| !item.body.is_empty());
    let link = 0.5;
    let root_w = (area.w * 0.2).clamp(1.5, 2.6);
    let free = area.w - root_w - link;
    let branch_w = if leaves { free * 0.33 } else { free };
    let leaf_w = free - branch_w - 0.16;
    let heads = labels(&spec.items, false);
    let rows: Vec<Vec<(Vec<Para>, f64)>> = spec
        .items
        .iter()
        .zip(&heads)
        .map(|(item, head)| {
            let mut row = vec![(head.clone(), branch_w - 2.0 * PAD)];
            if leaves {
                row.push((item.body.clone(), leaf_w - 2.0 * PAD));
            }
            row
        })
        .collect();
    let (size, heights) = fit_rows(board, &rows, area.h, GAP, BODY);
    let tops = starts(&heights, GAP, area);
    let middles: Vec<f64> = tops.iter().zip(&heights).map(|(top, tall)| top + tall / 2.0).collect();
    let (wire, bus) = (board.wire(), area.x + root_w + link / 2.0);
    let cy = area.center().1;
    board.line(&[(area.x + root_w, cy), (bus, cy)], wire, 2.0, false);
    board.line(
        &[(bus, middles[0].min(cy)), (bus, middles[middles.len() - 1].max(cy))],
        wire,
        2.0,
        false,
    );
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        let color = board.base(k, item.color);
        let x = area.x + root_w + link;
        board.line(&[(bus, middles[k]), (x, middles[k])], wire, 2.0, false);
        let (top, side) = (board.head(color), board.body(color));
        let text = item.body.clone();
        board.grouped(|board| {
            let at = Area::new(x, tops[k], branch_w, heights[k]);
            board.cell(Form::Rect, at, &top, head, size, MIDDLE);
            if !text.is_empty() {
                let at = Area::new(x + branch_w + 0.16, tops[k], leaf_w, heights[k]);
                board.cell(Form::Rect, at, &side, text, size, LEFT);
            }
        });
    }
    let tall = (area.h * 0.36).clamp(0.9, 2.0);
    let at = Area::new(area.x, cy - tall / 2.0, root_w, tall);
    core(board, &spec.center, at, Form::Round(0.12));
}

fn brace(x: f64, y: f64, width: f64, height: f64) -> Vec<(f64, f64)> {
    let bend = (height * 0.08).min(0.35);
    let arc = |from: (f64, f64), to: (f64, f64), flat_first: bool| -> Vec<(f64, f64)> {
        (0..=8)
            .map(|step| {
                let angle = f64::from(step) / 8.0 * TAU / 4.0;
                let (a, b) = if flat_first {
                    (angle.sin(), 1.0 - angle.cos())
                } else {
                    (1.0 - angle.cos(), angle.sin())
                };
                (from.0 + (to.0 - from.0) * a, from.1 + (to.1 - from.1) * b)
            })
            .collect()
    };
    let (middle, waist) = (x + width / 2.0, y + height / 2.0);
    let mut points = arc((x + width, y), (middle, y + bend), true);
    points.extend(arc((middle, waist - bend), (x, waist), false));
    points.extend(arc((x, waist), (middle, waist + bend), true));
    points.extend(arc((middle, y + height - bend), (x + width, y + height), false));
    points
}

fn bracket(board: &mut Board, spec: &Spec, area: Area) {
    let title_w = (area.w * 0.2).clamp(1.5, 2.5);
    let (gap, hook) = (0.1, 0.34);
    let x = area.x + title_w + 0.12 + hook + 0.14;
    let free = area.right() - x;
    let texts = spec.items.iter().any(|item| !item.body.is_empty());
    let name_w = if texts { free * 0.3 } else { free };
    let text_w = free - name_w - 0.1;
    let heads = whole(
        board,
        &spec
            .items
            .iter()
            .map(|item| Entry {
                label: item.label.clone(),
                body: Vec::new(),
                color: item.color,
            })
            .collect::<Vec<_>>(),
        0,
    );
    let rows: Vec<Vec<(Vec<Para>, f64)>> = spec
        .items
        .iter()
        .zip(&heads)
        .map(|(item, head)| {
            vec![
                (head.clone(), name_w - 0.24),
                (item.body.clone(), (text_w - 0.16).max(1.0)),
            ]
        })
        .collect();
    let (size, heights) = fit_rows(board, &rows, area.h, gap, BODY);
    let tops = starts(&heights, gap, area);
    let color = board.base(0, None);
    let end = tops[tops.len() - 1] + heights[heights.len() - 1];
    let hooked = brace(area.x + title_w + 0.12, tops[0], hook, end - tops[0]);
    board.line(&hooked, color, 3.0, false);
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        let own = board.base(k, item.color);
        let text = item.body.clone();
        let (at, ink) = (Area::new(x, tops[k], free, heights[k]), board.body(own).text);
        board.grouped(|board| {
            board.piece(Form::Rect, at, Ink::filled(tint(own, 0.92)), None);
            board.piece(Form::Rect, Area::new(x, at.y, 0.07, at.h), Ink::filled(own), None);
            let frame = Area::new(x + 0.18, at.y + 0.04, name_w - 0.24, at.h - 0.08);
            board.write(frame, head, size, ink, LEFT);
            if !text.is_empty() {
                let frame = Area::new(x + name_w + 0.1, at.y + 0.04, text_w - 0.16, at.h - 0.08);
                board.write(frame, text, size, ink, LEFT);
            }
        });
    }
    let tall = (area.h * 0.4).clamp(0.9, 2.2);
    let at = Area::new(area.x, tops[0] + (end - tops[0] - tall) / 2.0, title_w, tall);
    core(board, &spec.center, at, Form::Round(0.1));
}

fn fishbone(board: &mut Board, spec: &Spec, area: Area) {
    let head_w = (area.w * 0.2).clamp(1.5, 2.5);
    let columns = spec.items.len().div_ceil(2);
    let across = (area.w - head_w - 0.35) / columns as f64;
    let cy = area.center().1;
    let heads = labels(&spec.items, false);
    let texts = bodies(&spec.items);
    let label_w = across - 0.16;
    let head = board.fit(&slices(&heads), (label_w - 2.0 * PAD, 0.62), SMALL, "the cause");
    let label_h = board.tallest(&slices(&heads), label_w - 2.0 * PAD, head) + 0.18;
    let text_w = across - 0.62;
    let room = area.h / 2.0 - label_h - 0.26;
    let size = board.fit(&slices(&texts), (text_w, room), SMALL, "the detail");
    let spine = board.strong();
    board.line(&[(area.x, cy), (area.right() - head_w + 0.05, cy)], spine, 4.0, false);
    for (k, (item, label)) in spec.items.iter().zip(heads).enumerate() {
        let (column, above) = (k / 2, k % 2 == 0);
        let x = area.x + column as f64 * across;
        let color = board.base(k, item.color);
        let y = if above { area.y } else { area.bottom() - label_h };
        let near = if above { y + label_h } else { y };
        board.line(&[(x + 0.16, near), (x + 0.5, cy)], color, 2.5, false);
        let (tone, text) = (board.head(color), item.body.clone());
        board.grouped(|board| {
            let at = Area::new(x, y, label_w, label_h);
            board.cell(Form::Rect, at, &tone, label, head, MIDDLE);
            if !text.is_empty() {
                let needed = board.height(&text, text_w, size).min(room);
                let top = if above { near + 0.1 } else { near - 0.1 - needed };
                let frame = Area::new(x + 0.52, top, text_w, needed);
                let ink = board.plain();
                board.write(frame, text, size, ink, TOP_LEFT);
            }
        });
    }
    let tall = (area.h * 0.34).clamp(1.0, 1.9);
    let at = Area::new(area.right() - head_w, cy - tall / 2.0, head_w, tall);
    core(board, &spec.center, at, Form::Round(0.12));
}

fn cause_effect(board: &mut Board, spec: &Spec, area: Area) {
    let core_w = (area.w * 0.22).clamp(1.6, 2.6);
    let link = 0.75;
    let side = (area.w - core_w - 2.0 * link) / 2.0;
    let (cx, cy) = area.center();
    let tall = (area.h * 0.42).clamp(1.0, 2.2);
    let place = Area::around((cx, cy), core_w, tall);
    let columns = [
        (&spec.inputs, area.x, 0, true),
        (&spec.outputs, area.right() - side, 3, false),
    ];
    let most = spec.inputs.len().max(spec.outputs.len());
    let room = (area.h - GAP * (most - 1) as f64) / most as f64;
    let inner = side - 2.0 * PAD - BAR;
    let everything = columns.map(|(items, _, start, _)| whole(board, items, start)).concat();
    let size = board.fit(&slices(&everything), (inner, room - 0.16), BODY, "the text");
    let height = (board.tallest(&slices(&everything), inner, size) + 0.26).min(room);
    for (items, x, start, incoming) in columns {
        let texts = whole(board, items, start);
        let count = items.len();
        let top = cy - (count as f64 * (height + GAP) - GAP) / 2.0;
        for (k, (item, text)) in items.iter().zip(texts).enumerate() {
            let at = Area::new(x, top + k as f64 * (height + GAP), side, height);
            let color = tint(board.base(start + k, item.color), 0.15);
            let spread = place.y + place.h * (k as f64 + 1.0) / (count as f64 + 1.0);
            let (from, to) = if incoming {
                ((at.right() + 0.04, at.center().1), (place.x - 0.06, spread))
            } else {
                ((place.right() + 0.04, spread), (at.x - 0.06, at.center().1))
            };
            board.line(&[from, to], color, 2.25, true);
            barred(board, (start + k, item), at, text, size, incoming);
        }
    }
    core(board, &spec.center, place, Form::Round(0.14));
}

fn arrowed(x: f64, y: f64, width: f64, height: f64, notch: f64, first: bool) -> Vec<(f64, f64)> {
    let mut points = vec![
        (x, y),
        (x + width - notch, y),
        (x + width, y + height / 2.0),
        (x + width - notch, y + height),
        (x, y + height),
    ];
    if !first {
        points.push((x + notch, y + height / 2.0));
    }
    points
}

fn sequence(board: &mut Board, spec: &Spec, area: Area) {
    let count = spec.items.len();
    let rows = if count > 5 { 2 } else { 1 };
    let columns = count.div_ceil(rows);
    let between = 0.28;
    let tall = (area.h - between * (rows - 1) as f64) / rows as f64;
    let across = (area.w - 0.05 * (columns - 1) as f64) / columns as f64;
    let (heads, texts) = (labels(&spec.items, spec.numbers), bodies(&spec.items));
    let notch = 0.24;
    let label_w = across - 2.0 * notch - 0.1;
    let some = texts.iter().any(|text| !text.is_empty());
    let head = board.fit(&slices(&heads), (label_w, tall * 0.42), HEAD, "the step");
    let head_h = (board.tallest(&slices(&heads), label_w, head) + 0.26).max(0.66);
    let room = tall - head_h - 0.1;
    let text_w = across - 0.14 - 2.0 * PAD;
    let (body, body_h) = if some {
        let body = board.fit(&slices(&texts), (text_w, room - 0.24), board.under(head), "the text");
        let needed = board.tallest(&slices(&texts), text_w, body) + 0.26;
        (body, needed.max(0.6).min(room))
    } else {
        (BODY.1, 0.0)
    };
    let used = rows as f64 * (head_h + if some { 0.1 + body_h } else { 0.0 }) + between * (rows - 1) as f64;
    let top = area.y + (area.h - used) / 2.0;
    for (k, (item, label)) in spec.items.iter().zip(heads).enumerate() {
        let (row, column) = (k / columns, k % columns);
        let x = area.x + column as f64 * (across + 0.05);
        let y = top + row as f64 * (used + between) / rows as f64;
        let color = board.base(k, item.color);
        let (tone, below) = (board.head(color), board.body(color));
        let text = item.body.clone();
        board.grouped(|board| {
            board.polygon(&arrowed(x, y, across, head_h, notch, column == 0), tone.ink);
            let left = if column == 0 { notch * 0.5 } else { notch + 0.04 };
            let frame = Area::new(x + left, y + 0.04, across - left - notch, head_h - 0.08);
            board.write(frame, label, head, tone.text, MIDDLE);
            if !text.is_empty() {
                let at = Area::new(x, y + head_h + 0.1, across - 0.14, body_h);
                board.cell(Form::Rect, at, &below, text, body, TOP_LEFT);
            }
        });
    }
}

fn steps(board: &mut Board, spec: &Spec, area: Area) {
    let count = spec.items.len();
    let across = (area.w - 0.08 * (count - 1) as f64) / count as f64;
    let heads = labels(&spec.items, spec.numbers);
    let fitted = fit_panels(board, &heads, &bodies(&spec.items), across, area.h * 0.62);
    let least = fitted.total();
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        let tall = least + (area.h - least) * k as f64 / (count - 1) as f64;
        let place = (area.x + k as f64 * (across + 0.08), area.bottom() - tall, across);
        let own = Fitted {
            body_h: tall - fitted.head_h,
            ..fitted
        };
        panel(board, (k, item), place, &own, head);
    }
}

fn timeline(board: &mut Board, spec: &Spec, area: Area) {
    let count = spec.items.len();
    let step = area.w / (count + 1) as f64;
    let width = (2.0 * step - GAP).min(area.w * 0.48);
    let cy = area.center().1;
    let room = area.h / 2.0 - 0.42;
    let texts = whole(board, &spec.items, 0);
    let size = board.fit(&slices(&texts), (width - 2.0 * PAD, room - 0.16), BODY, "the event");
    let wire = board.wire();
    board.line(&[(area.x, cy), (area.right(), cy)], wire, 3.5, true);
    for (k, (item, text)) in spec.items.iter().zip(texts).enumerate() {
        let x = area.x + step * (k + 1) as f64;
        let above = k % 2 == 0;
        let tall = (board.height(&text, width - 2.0 * PAD, size) + 0.26).min(room);
        let y = if above { cy - 0.42 - tall } else { cy + 0.42 };
        let color = board.base(k, item.color);
        let near = if above { y + tall } else { y };
        board.line(&[(x, cy), (x, near)], color, 2.0, false);
        let left = (x - width / 2.0).clamp(area.x, area.right() - width);
        let tone = board.body(color);
        board.grouped(|board| {
            let at = Area::new(left, y, width, tall);
            board.cell(Form::Rect, at, &tone, text, size, LEFT);
            let edge = if above { at.bottom() - 0.06 } else { at.y };
            board.piece(Form::Rect, Area::new(left, edge, width, 0.06), Ink::filled(color), None);
        });
        let dot = Ink::filled(color).edged(board.ground(), 2.5);
        board.piece(Form::Ellipse, Area::around((x, cy), 0.3, 0.3), dot, None);
    }
}

fn cycle(board: &mut Board, spec: &Spec, area: Area) {
    let count = spec.items.len();
    let width = (area.w / 3.2).min(3.0);
    let limit = if count > 6 { area.h * 0.22 } else { area.h / 3.3 };
    let texts = whole(board, &spec.items, 0);
    let inner = width - 2.0 * PAD;
    let size = board.fit(&slices(&texts), (inner, limit - 0.14), SMALL, "the step");
    let tall = (board.tallest(&slices(&texts), inner, size) + 0.24).max(0.6).min(limit);
    let (cx, cy) = area.center();
    let (rx, ry) = ((area.w - width) / 2.0, (area.h - tall) / 2.0);
    let spots: Vec<(f64, f64)> = (0..count)
        .map(|k| {
            let angle = TAU * (k as f64 / count as f64 - 0.25);
            (cx + rx * angle.cos(), cy + ry * angle.sin())
        })
        .collect();
    let edge = |(x, y): (f64, f64), (dx, dy): (f64, f64)| {
        let across = if dx == 0.0 { f64::MAX } else { width / 2.0 / dx.abs() };
        let down = if dy == 0.0 { f64::MAX } else { tall / 2.0 / dy.abs() };
        let reach = across.min(down) + 0.07;
        (x + dx * reach, y + dy * reach)
    };
    let wire = board.wire();
    for k in 0..count {
        let (from, to) = (spots[k], spots[(k + 1) % count]);
        let far = (to.0 - from.0).hypot(to.1 - from.1);
        let way = ((to.0 - from.0) / far, (to.1 - from.1) / far);
        let (start, end) = (edge(from, way), edge(to, (-way.0, -way.1)));
        if (end.0 - start.0) * way.0 + (end.1 - start.1) * way.1 > 0.15 {
            board.line(&[start, end], wire, 2.5, true);
        }
    }
    let (inside_w, inside_h) = ((2.0 * rx - width - 0.4).min(3.2), (2.0 * ry - tall - 0.35).min(1.7));
    if !spec.center.is_empty() && inside_w > 1.2 && inside_h > 0.6 {
        core(
            board,
            &spec.center,
            Area::around((cx, cy), inside_w, inside_h),
            Form::Ellipse,
        );
    }
    for (k, (item, text)) in spec.items.iter().zip(texts).enumerate() {
        let color = board.base(k, item.color);
        let tone = Tone {
            ink: board.body(color).ink.edged(color, 1.75),
            text: board.body(color).text,
        };
        let at = Area::around(spots[k], width, tall);
        board.cell(Form::Round(0.12), at, &tone, text, size, MIDDLE);
    }
}

fn grid(count: usize, wide: bool) -> usize {
    match count {
        0..=3 => count.max(1),
        4 => {
            if wide {
                4
            } else {
                2
            }
        }
        5 | 6 | 9 => 3,
        7 | 8 => 4,
        10 => 5,
        _ => 4,
    }
}

fn cards(board: &mut Board, spec: &Spec, area: Area) {
    let count = spec.items.len();
    let texts = bodies(&spec.items);
    let some = texts.iter().any(|text| !text.is_empty());
    let longest = texts.iter().flatten().map(|para| para.text.len()).sum::<usize>() / count.max(1);
    let columns = grid(count, area.w > 9.0 && longest < 130);
    let rows = count.div_ceil(columns);
    let across = (area.w - GAP * (columns - 1) as f64) / columns as f64;
    let room = (area.h - GAP * (rows - 1) as f64) / rows as f64;
    let badge = if spec.numbers { 0.56 } else { 0.0 };
    let heads = labels(&spec.items, false);
    let head_w = across - badge - 2.0 * PAD;
    let share = if some { 0.42 } else { 1.0 };
    let head = board.fit(&slices(&heads), (head_w, room * share - 0.18), HEAD, "the card");
    let head_h = (board.tallest(&slices(&heads), head_w, head) + 0.22)
        .max(0.58)
        .min(room);
    let inner = across - 2.0 * PAD;
    let (body, body_h) = if some {
        let body = board.fit(
            &slices(&texts),
            (inner, room - head_h - 0.24),
            board.under(head),
            "the text",
        );
        let needed = board.tallest(&slices(&texts), inner, body) + 0.28;
        (body, needed.max(0.5).min(room - head_h))
    } else {
        (BODY.1, 0.0)
    };
    let tall = head_h + body_h;
    let top = area.y + (area.h - rows as f64 * tall - GAP * (rows - 1) as f64) / 2.0;
    for (k, (item, label)) in spec.items.iter().zip(heads).enumerate() {
        let (row, column) = (k / columns, k % columns);
        let in_row = columns.min(count - row * columns);
        let shift = (columns - in_row) as f64 * (across + GAP) / 2.0;
        let x = area.x + shift + column as f64 * (across + GAP);
        let y = top + row as f64 * (tall + GAP);
        let color = board.base(k, item.color);
        let (upper, lower) = (board.head(color), board.body(color));
        let text = item.body.clone();
        board.grouped(|board| {
            let at = Area::new(x, y, across, head_h);
            board.piece(Form::Rect, at, upper.ink, None);
            let frame = Area::new(x + badge + PAD, y + 0.04, head_w, head_h - 0.08);
            board.write(frame, label, head, upper.text, LEFT);
            if badge > 0.0 {
                let size = (head_h - 0.16).min(0.42);
                board.number((x + 0.34, y + head_h / 2.0), size, k + 1, upper.text);
            }
            if some {
                let at = Area::new(x, y + head_h, across, body_h);
                board.cell(Form::Rect, at, &lower, text, body, TOP_LEFT);
            }
        });
    }
}

fn honeycomb(board: &mut Board, spec: &Spec, area: Area) {
    let rows: &[usize] = match spec.items.len() {
        2 => &[2],
        3 => &[3],
        4 => &[4],
        5 => &[3, 2],
        6 => &[3, 3],
        7 => &[4, 3],
        8 => &[4, 4],
        9 => &[3, 3, 3],
        _ => &[3, 4, 3],
    };
    let widest = rows.iter().copied().max().unwrap_or(1);
    let brick = if rows.len() > 1 && rows.iter().all(|row| *row == widest) {
        0.5
    } else {
        0.0
    };
    let gap = 0.1;
    let across = widest as f64 + brick;
    let stack = 1.0 + 0.75 * (rows.len() - 1) as f64;
    let tall = (area.h - gap * (rows.len() - 1) as f64) / stack;
    let width = ((area.w - gap * (across - 1.0)) / across).min(tall * HEXAGON);
    let tall = tall.min(width * HEXAGON);
    let texts = whole(board, &spec.items, 0);
    let frame = (width * 0.84, tall * 0.62);
    let size = board.fit(&slices(&texts), frame, SMALL, "the cell");
    let top = area.y + (area.h - tall * stack - gap * (rows.len() - 1) as f64) / 2.0;
    let pitch = width + gap;
    let places = rows.iter().enumerate().flat_map(|(row, cells)| {
        let shift = if row % 2 == 1 { brick } else { -brick } * pitch / 2.0;
        let left = area.center().0 - (*cells as f64 * pitch - gap) / 2.0 + shift;
        (0..*cells).map(move |column| (left + column as f64 * pitch, top + row as f64 * (tall * 0.75 + gap)))
    });
    for (k, ((item, text), (x, y))) in spec.items.iter().zip(texts).zip(places).enumerate() {
        let at = Area::new(x, y, width, tall);
        let cut = tall * 0.25;
        let points = [
            (at.center().0, at.y),
            (at.right(), at.y + cut),
            (at.right(), at.bottom() - cut),
            (at.center().0, at.bottom()),
            (at.x, at.bottom() - cut),
            (at.x, at.y + cut),
        ];
        let color = board.base(k, item.color);
        let ink = board.body(color).ink.edged(color, 2.25);
        let plain = board.body(color).text;
        board.grouped(|board| {
            board.polygon(&points, ink);
            let frame = Area::around(at.center(), frame.0, frame.1);
            board.write(frame, text, size, plain, MIDDLE);
        });
    }
}

fn levels(board: &mut Board, spec: &Spec, area: Area, upright: bool) {
    let count = spec.items.len();
    let wide = (area.w * 0.4).min(area.h * 1.2);
    let gap = 0.06;
    let tall = (area.h - gap * (count - 1) as f64) / count as f64;
    let (cx, x) = (area.x + wide / 2.0, area.x + wide + 0.55);
    let room = area.right() - x;
    let texts = open(board, &spec.items);
    let size = board.fit(&slices(&texts), (room, tall - 0.06), BODY, "the level");
    let half_at = |y: f64| {
        let share = (y - area.y) / area.h;
        let share = if upright {
            0.02 + share * 0.98
        } else {
            1.0 - share * 0.72
        };
        wide / 2.0 * share
    };
    for (k, (item, text)) in spec.items.iter().zip(texts).enumerate() {
        let y = area.y + k as f64 * (tall + gap);
        let (upper, lower) = (half_at(y), half_at(y + tall));
        let color = board.base(k, item.color);
        let points = [
            (cx - upper, y),
            (cx + upper, y),
            (cx + lower, y + tall),
            (cx - lower, y + tall),
        ];
        let tone = board.head(color);
        let middle = y + tall / 2.0;
        let edge = cx + (upper + lower) / 2.0;
        board.line(
            &[(edge + 0.06, middle), (x - 0.12, middle)],
            tint(color, 0.35),
            1.5,
            false,
        );
        board.grouped(|board| {
            board.polygon(&points, tone.ink);
            if spec.numbers {
                let size = (tall * 30.0).clamp(11.0, 22.0);
                let low = if upright && k == 0 { tall * 0.18 } else { 0.0 };
                let frame = Area::new(cx - 0.4, y + low, 0.8, tall - low);
                let digit = vec![Para::bold(&(k + 1).to_string())];
                board.write(frame, digit, size, tone.text, MIDDLE);
            }
        });
        let ink = board.plain();
        board.write(Area::new(x, y, room, tall), text, size, ink, LEFT);
    }
}

fn pyramid(board: &mut Board, spec: &Spec, area: Area) {
    levels(board, spec, area, true);
}

fn funnel(board: &mut Board, spec: &Spec, area: Area) {
    levels(board, spec, area, false);
}

fn target(board: &mut Board, spec: &Spec, area: Area) {
    let count = spec.items.len();
    let size = area.h.min(area.w * 0.42);
    let center = (area.x + size / 2.0, area.center().1);
    let x = area.x + size + 0.7;
    let room = area.right() - x;
    let tall = (area.h - 0.1 * (count - 1) as f64) / count as f64;
    let texts = open(board, &spec.items);
    let text_w = room - 0.55;
    let fitted = board.fit(&slices(&texts), (text_w, tall - 0.08), BODY, "the ring");
    for k in (0..count).rev() {
        let across = size * (k + 1) as f64 / count as f64;
        let color = board.base(k, spec.items[k].color);
        let ink = board.head(color).ink;
        let ink = if ink.stroke.is_some() {
            ink
        } else {
            ink.edged(board.ground(), 2.0)
        };
        board.piece(Form::Ellipse, Area::around(center, across, across), ink, None);
    }
    for (k, (item, text)) in spec.items.iter().zip(texts).enumerate() {
        let y = area.y + k as f64 * (tall + 0.1);
        let middle = y + tall / 2.0;
        let color = board.base(k, item.color);
        let ring = size / 2.0 * (k as f64 + 0.5) / count as f64;
        let lift = ((middle - center.1) / (size / 2.0)).clamp(-0.8, 0.8);
        let from = if k == 0 {
            center
        } else {
            (center.0 + ring * (1.0 - lift * lift).sqrt(), center.1 + ring * lift)
        };
        let shade = board.deep(color, board.ground());
        board.line(&[from, (x - 0.02, middle)], shade, 1.5, false);
        board.piece(Form::Ellipse, Area::around(from, 0.11, 0.11), Ink::filled(shade), None);
        board.number((x + 0.2, middle), 0.4, k + 1, shade);
        let ink = board.plain();
        board.write(Area::new(x + 0.55, y, text_w, tall), text, fitted, ink, LEFT);
    }
}

fn venn(board: &mut Board, spec: &Spec, area: Area) {
    let three = spec.items.len() == 3;
    let (width, tall) = if three {
        (area.w * 0.46, area.h * 0.67)
    } else {
        (area.w * 0.6, area.h)
    };
    let (cx, cy) = area.center();
    let centers = if three {
        vec![
            (cx, area.y + tall / 2.0),
            (cx - area.w * 0.14, area.bottom() - tall / 2.0),
            (cx + area.w * 0.14, area.bottom() - tall / 2.0),
        ]
    } else {
        vec![(area.x + width / 2.0, cy), (area.right() - width / 2.0, cy)]
    };
    for (k, (item, center)) in spec.items.iter().zip(&centers).enumerate() {
        let color = board.base(k, item.color);
        let ink = Ink {
            alpha: 0.3,
            ..Ink::filled(color).edged(color, 2.0)
        };
        board.piece(Form::Ellipse, Area::around(*center, width, tall), ink, None);
    }
    let overlap = 2.0 * width - area.w;
    let frames = if three {
        vec![
            Area::around((cx, area.y + tall * 0.27), width * 0.58, tall * 0.36),
            Area::around(
                (centers[1].0 - width * 0.2, area.bottom() - tall * 0.38),
                width * 0.42,
                tall * 0.44,
            ),
            Area::around(
                (centers[2].0 + width * 0.2, area.bottom() - tall * 0.38),
                width * 0.42,
                tall * 0.44,
            ),
        ]
    } else {
        let own = width - overlap;
        vec![
            Area::new(area.x + own * 0.16, area.y + tall * 0.17, own * 0.8, tall * 0.66),
            Area::new(area.right() - own * 0.96, area.y + tall * 0.17, own * 0.8, tall * 0.66),
        ]
    };
    let texts = whole(board, &spec.items, 0);
    let room = (frames[1].w, frames[1].h.min(frames[0].h));
    let size = board.fit(&slices(&texts), room, SMALL, "the set");
    let ink = board.plain();
    for (frame, text) in frames.into_iter().zip(texts) {
        let text = text.into_iter().map(|para| para.colored(ink)).collect();
        board.write(frame, text, size, ink, MIDDLE);
    }
    let mut common = spec.common.clone();
    if common.is_empty() && !spec.center.is_empty() {
        common.push(Para::bold(&spec.center));
    }
    if !common.is_empty() {
        let frame = if three {
            Area::around((cx, area.y + area.h * 0.55), area.w * 0.13, area.h * 0.17)
        } else {
            Area::around((cx, cy), overlap * 0.82, tall * 0.56)
        };
        common.iter_mut().for_each(|para| {
            para.bullet = false;
            para.bold = true;
        });
        let sizes = (board.under(size).0, SMALL.1 - 1.0);
        let size = board.fit(&[&common], (frame.w, frame.h), sizes, "what they share");
        board.write(frame, common, size, ink, MIDDLE);
    }
}

fn versus(board: &mut Board, spec: &Spec, area: Area) {
    let between = 1.24;
    let across = (area.w - between) / 2.0;
    let heads = labels(&spec.items, false);
    let fitted = fit_panels(board, &heads, &bodies(&spec.items), across, area.h);
    let y = area.y + (area.h - fitted.total()) / 2.0;
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        panel(
            board,
            (k, item),
            (area.x + k as f64 * (across + between), y, across),
            &fitted,
            head,
        );
    }
    let text = if spec.center.is_empty() { "VS" } else { &spec.center };
    core(
        board,
        text,
        Area::around((area.center().0, y + fitted.total() / 2.0), 1.0, 1.0),
        Form::Ellipse,
    );
}

fn balance(board: &mut Board, spec: &Spec, area: Area) {
    let across = (area.w - 1.5) / 2.0;
    let lean = match spec.tilt.as_str() {
        "left" => 0.22,
        "right" => -0.22,
        _ => 0.0,
    };
    let (beam, hang) = (area.y + 0.34, 0.42);
    let heads = labels(&spec.items, false);
    let room = area.h - 0.34 - hang - 0.22 - 0.1;
    let fitted = fit_panels(board, &heads, &bodies(&spec.items), across, room);
    let cx = area.center().0;
    let ends = [
        (area.x + across / 2.0, beam + lean),
        (area.right() - across / 2.0, beam - lean),
    ];
    let dark = board.strong();
    let foot = area.bottom();
    board.line(&[(cx, beam), (cx, foot - 0.3)], dark, 5.0, false);
    board.line(&ends, dark, 5.0, false);
    board.polygon(
        &[(cx - 0.55, foot), (cx, foot - 0.62), (cx + 0.55, foot)],
        Ink::filled(dark),
    );
    board.piece(
        Form::Ellipse,
        Area::around((cx, beam), 0.3, 0.3),
        Ink::filled(dark),
        None,
    );
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        let (x, y) = ends[k];
        let top = y + hang;
        for side in [-0.32, 0.32] {
            board.line(&[(x, y), (x + across * side, top)], dark, 1.5, false);
        }
        panel(board, (k, item), (x - across / 2.0, top, across), &fitted, head);
    }
}

fn quadrants(board: &mut Board, spec: &Spec, area: Area) {
    let (x_name, y_name) = &spec.axes;
    let strip = |name: &str| if name.is_empty() { 0.0 } else { 0.34 };
    let (above, below) = (strip(y_name), strip(x_name));
    let grid = Area::new(area.x, area.y + above, area.w, area.h - above - below);
    let (across, tall) = ((grid.w - GAP) / 2.0, (grid.h - GAP) / 2.0);
    let heads = labels(&spec.items, false);
    let texts = bodies(&spec.items);
    let mut fitted = fit_panels(board, &heads, &texts, across, tall);
    if fitted.body_h > 0.0 {
        fitted.body_h = tall - fitted.head_h;
    } else {
        fitted.head_h = tall;
    }
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        let place = (
            grid.x + (k % 2) as f64 * (across + GAP),
            grid.y + (k / 2) as f64 * (tall + GAP),
            across,
        );
        panel(board, (k, item), place, &fitted, head);
    }
    let wire = board.wire();
    let shade = board.deep(wire, board.ground());
    if above > 0.0 {
        let frame = Area::new(area.x + 0.3, area.y, area.w - 0.3, above - 0.04);
        board.line(
            &[(area.x + 0.12, area.y + above - 0.05), (area.x + 0.12, area.y + 0.02)],
            shade,
            2.0,
            true,
        );
        board.write(frame, vec![Para::bold(y_name)], AXIS, shade, LEFT);
    }
    if below > 0.0 {
        let y = area.bottom() - below / 2.0 + 0.02;
        board.line(&[(area.right() - 0.5, y), (area.right() - 0.04, y)], shade, 2.0, true);
        let frame = Area::new(area.x, area.bottom() - below + 0.04, area.w - 0.6, below - 0.04);
        board.write(
            frame,
            vec![Para::bold(x_name)],
            AXIS,
            shade,
            (Align::Right, Anchor::Middle),
        );
    }
    if !spec.center.is_empty() {
        let size = (tall * 0.6).clamp(0.9, 1.5);
        core(
            board,
            &spec.center,
            Area::around(grid.center(), size, size),
            Form::Ellipse,
        );
    }
}

fn temple(board: &mut Board, spec: &Spec, area: Area) {
    let count = spec.items.len();
    let (cx, roof) = (area.center().0, (area.h * 0.26).clamp(0.8, 1.35));
    let floor = if spec.base.is_empty() { 0.22 } else { 0.56 };
    let tone = board.core();
    board.grouped(|board| {
        board.polygon(
            &[(area.x, area.y + roof), (cx, area.y), (area.right(), area.y + roof)],
            tone.ink,
        );
        let frame = Area::new(cx - area.w * 0.24, area.y + roof * 0.36, area.w * 0.48, roof * 0.6);
        let paras = vec![Para::bold(&spec.center)];
        let size = board.fit(&[&paras], (frame.w, frame.h), CENTER, "the roof");
        board.write(frame, paras, size, tone.text, MIDDLE);
    });
    let top = area.y + roof + 0.08;
    let room = area.bottom() - floor - 0.08 - top;
    let across = (area.w - 0.5 - 0.24 * (count - 1) as f64) / count as f64;
    let heads = labels(&spec.items, false);
    let mut fitted = fit_panels(board, &heads, &bodies(&spec.items), across, room);
    if fitted.body_h > 0.0 {
        fitted.body_h = room - fitted.head_h;
    } else {
        fitted.head_h = room;
    }
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        panel(
            board,
            (k, item),
            (area.x + 0.25 + k as f64 * (across + 0.24), top, across),
            &fitted,
            head,
        );
    }
    let at = Area::new(area.x, area.bottom() - floor, area.w, floor);
    if spec.base.is_empty() {
        board.piece(Form::Rect, at, tone.ink, None);
    } else {
        let paras = vec![Para::bold(&spec.base)];
        let size = board.fit(&[&paras], (at.w - 0.6, at.h - 0.08), (17.0, 11.0), "the base");
        let tone = board.core();
        board.cell(Form::Rect, at, &tone, paras, size, MIDDLE);
    }
}

fn figures(board: &mut Board, spec: &Spec, area: Area) {
    let count = spec.items.len();
    let columns = grid(count, true);
    let rows = count.div_ceil(columns);
    let across = (area.w - 0.3 * (columns - 1) as f64) / columns as f64;
    let room = (area.h - 0.24 * (rows - 1) as f64) / rows as f64;
    let inner = across - 0.1;
    let heads = labels(&spec.items, false);
    let texts = bodies(&spec.items);
    let big = board.fit(&slices(&heads), (inner, room * 0.5), (60.0, 16.0), "the figure");
    let big_h = board.tallest(&slices(&heads), inner, big);
    let size = board.fit(&slices(&texts), (inner, room - big_h - 0.3), BODY, "the text");
    let text_h = board
        .tallest(&slices(&texts), inner, size)
        .min(room - big_h - 0.3)
        .max(0.0);
    let tall = big_h + text_h + 0.3;
    let top = area.y + (area.h - rows as f64 * tall - 0.24 * (rows - 1) as f64) / 2.0;
    for (k, (item, head)) in spec.items.iter().zip(heads).enumerate() {
        let (row, column) = (k / columns, k % columns);
        let in_row = columns.min(count - row * columns);
        let shift = (columns - in_row) as f64 * (across + 0.3) / 2.0;
        let x = area.x + shift + column as f64 * (across + 0.3);
        let y = top + row as f64 * (tall + 0.24);
        let color = board.base(k, item.color);
        let shade = board.deep(color, board.ground());
        let ink = board.plain();
        let text = item.body.clone();
        board.grouped(|board| {
            board.piece(Form::Rect, Area::new(x, y, across, 0.06), Ink::filled(color), None);
            let frame = Area::new(x + 0.05, y + 0.14, inner, big_h);
            board.write(frame, head, big, shade, LEFT);
            if !text.is_empty() {
                let frame = Area::new(x + 0.05, y + 0.2 + big_h, inner, text_h);
                board.write(frame, text, size, ink, TOP_LEFT);
            }
        });
    }
}
