use tpt_pdf_core::document::Rect;

pub struct InteractiveFeatures {
    pub zoom: ZoomController,
    pub pan: PanController,
    pub search: SearchController,
    pub bookmarks: BookmarkController,
    pub annotations: AnnotationController,
}

pub struct ZoomController;

impl ZoomController {
    pub fn zoom_in(&mut self) {
        todo!("Implement zoom in")
    }

    pub fn zoom_out(&mut self) {
        todo!("Implement zoom out")
    }

    pub fn zoom_to_fit(&mut self) {
        todo!("Implement zoom to fit")
    }

    pub fn zoom_to_width(&mut self) {
        todo!("Implement zoom to width")
    }
}

pub struct PanController;
pub struct SearchController;
pub struct BookmarkController;

impl SearchController {
    pub fn search(&self, _query: &str) -> Vec<SearchResult> {
        todo!("Implement search")
    }

    pub fn next_result(&mut self) {
        todo!("Implement next result")
    }

    pub fn previous_result(&mut self) {
        todo!("Implement previous result")
    }
}

pub struct SearchResult;

pub struct AnnotationController;

impl AnnotationController {
    pub fn add_highlight(&mut self, _rect: Rect, _color: tpt_pdf_render::color::Color) {
        todo!("Implement highlight annotation")
    }

    pub fn add_underline(&mut self, _rect: Rect, _color: tpt_pdf_render::color::Color) {
        todo!("Implement underline annotation")
    }

    pub fn add_note(&mut self, _position: Point, _text: &str) {
        todo!("Implement note annotation")
    }

    pub fn remove_annotation(&mut self, _id: AnnotationId) {
        todo!("Implement remove annotation")
    }
}

pub struct Point;
pub struct AnnotationId;
