use crate::screen::Area;
pub type Point = (i32, i32);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Crop,
    Pen,
    Arrow,
    Rectangle,
    Ellipse,
    Text,
}
pub const COLORS: [u32; 6] = [0xff405d, 0xffd231, 0x24eca3, 0x34a2ff, 0xffffff, 0x131921];

#[derive(Debug)]
pub struct Mark {
    pub tool: Tool,
    pub color: u32,
    pub size: i32,
    pub start: Point,
    pub end: Point,
    pub points: Vec<Point>,
    pub text: Vec<u16>,
}
pub struct Editor {
    pub frame: Area,
    pub selection: Option<Area>,
    pub tool: Tool,
    pub color: usize,
    pub width: i32,
    pub marks: Vec<Mark>,
    pub typing: bool,
    drag: Option<Point>,
}

impl Editor {
    pub fn new(w: i32, h: i32) -> Self {
        Self {
            frame: Area { x: 0, y: 0, w, h },
            selection: None,
            tool: Tool::Crop,
            color: 0,
            width: 3,
            marks: vec![],
            typing: false,
            drag: None,
        }
    }
    pub fn area(&self) -> Area {
        self.selection.unwrap_or(self.frame)
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn choose(&mut self, tool: Tool) {
        self.typing = false;
        self.tool = tool;
    }
    pub fn begin(&mut self, p: Point) {
        self.typing = false;
        if self.tool == Tool::Crop {
            self.selection = Some(Area::from_points(p, p));
            self.drag = Some(p);
        } else {
            let r = self.area();
            if p.0 < r.x || p.1 < r.y || p.0 >= r.x + r.w || p.1 >= r.y + r.h {
                return;
            }
            self.marks.push(Mark {
                tool: self.tool,
                color: COLORS[self.color],
                size: self.width,
                start: p,
                end: p,
                points: vec![p],
                text: vec![],
            });
            self.typing = self.tool == Tool::Text;
            if !self.typing {
                self.drag = Some(p);
            }
        }
    }
    pub fn update(&mut self, p: Point) {
        let Some(start) = self.drag else { return };
        let point = (p.0.clamp(0, self.frame.w), p.1.clamp(0, self.frame.h));
        if self.tool == Tool::Crop {
            self.selection = Some(Area::from_points(start, point));
        } else if let Some(mark) = self.marks.last_mut() {
            mark.end = point;
            if mark.tool == Tool::Pen && mark.points.last() != Some(&point) {
                mark.points.push(point);
            }
        }
    }
    pub fn end(&mut self, p: Point) {
        self.update(p);
        if self.drag.take().is_some() && self.tool == Tool::Crop {
            let r = self.area();
            if r.w < 2 || r.h < 2 {
                self.selection = None;
            } else {
                self.tool = Tool::Pen;
            }
        }
    }
    pub fn character(&mut self, c: u16) {
        if self.typing {
            if let Some(mark) = self.marks.last_mut() {
                if c == 8 {
                    if mark
                        .text
                        .pop()
                        .is_some_and(|v| (0xdc00..=0xdfff).contains(&v))
                    {
                        mark.text.pop();
                    }
                } else if c >= 32 || c == 10 {
                    mark.text.push(c);
                }
            }
        }
    }
    pub fn undo(&mut self) {
        self.typing = false;
        if self.marks.pop().is_none() {
            self.selection = None;
            self.tool = Tool::Crop;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_keeps_crop_editable() {
        let mut e = Editor::new(7680, 2166);
        e.begin((4100, 900));
        e.end((3700, 100));
        assert_eq!(
            e.area(),
            Area {
                x: 3700,
                y: 100,
                w: 400,
                h: 800
            }
        );
        assert_eq!(e.tool, Tool::Pen);
        for tool in [
            Tool::Pen,
            Tool::Arrow,
            Tool::Rectangle,
            Tool::Ellipse,
            Tool::Text,
        ] {
            e.choose(tool);
            e.begin((3840, 300));
            e.end((4000, 400));
        }
        for c in "4K 🎥".encode_utf16() {
            e.character(c);
        }
        e.character(8);
        assert_eq!(String::from_utf16(&e.marks[4].text).unwrap(), "4K ");
        for _ in 0..5 {
            e.undo();
        }
        assert!(e.selection.is_some());
        e.undo();
        assert!(e.selection.is_none());
    }
}
