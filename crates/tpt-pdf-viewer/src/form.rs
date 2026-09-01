use tpt_pdf_core::PdfDocument;

pub struct FormFiller;

impl FormFiller {
    pub fn get_fields(&self, _doc: &PdfDocument) -> Vec<FormField> {
        todo!("Implement form field extraction")
    }

    pub fn set_field_value(
        &self,
        _doc: &mut PdfDocument,
        _field_name: &str,
        _value: &str,
    ) -> crate::PdfResult<()> {
        todo!("Implement form field value setting")
    }

    pub fn flatten_form(&self, _doc: &mut PdfDocument) -> crate::PdfResult<()> {
        todo!("Implement form flattening")
    }
}

pub enum FormField {
    TextField {
        name: String,
        value: String,
        max_length: Option<usize>,
    },
    Checkbox {
        name: String,
        checked: bool,
    },
    RadioButton {
        name: String,
        selected: Option<String>,
    },
    Dropdown {
        name: String,
        options: Vec<String>,
        selected: Option<String>,
    },
    Button {
        name: String,
        action: Option<FormAction>,
    },
}

pub enum FormAction {
    Submit(String),
    Reset,
    JavaScript(String),
}
