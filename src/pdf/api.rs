//! The viewer's PDFium imports. Keep each C symbol next to its Windows signature.
//! tools/test_pdfium.py compares this list with the headers supplied with the DLL.
use super::*;
use std::ffi::c_char;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HSTRING, s};

pub(super) type FAnnot = *mut c_void;

/// How many windows' PDF threads use PDFium. It is one library with one state in the process:
/// set up with the first of them, and taken down only with the last.
static USERS: Mutex<usize> = Mutex::new(0);

// If even one symbol is missing, drop the module without initialising PDFium.
struct Module(HMODULE);

impl Drop for Module {
    fn drop(&mut self) {
        unsafe { let _ = FreeLibrary(self.0); }
    }
}

macro_rules! resolve {
    ($module:ident, $symbol:literal, $signature:ty) => {{
        let address = unsafe { GetProcAddress($module.0, s!($symbol)) }
            .ok_or_else(|| format!("pdfium.dll has no {}", $symbol))?;
        // SAFETY: the signatures below follow the bundled FPDF_CALLCONV declarations.
        // Api owns the DLL until after FPDF_DestroyLibrary has returned.
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $signature>(address) }
    }};
}

macro_rules! pdfium_api {
    ($($field:ident: $signature:ty = $symbol:literal;)+) => {
        pub struct Api {
            _module: Module,
            $(pub(super) $field: $signature,)+
        }

        impl Api {
            pub fn load(dir: &Path) -> Result<Self, String> {
                let path = dir.join("pdfium.dll");
                if !path.is_absolute() {
                    return Err("Skyleaf couldn't find its own folder to load pdfium.dll from".into());
                }
                let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
                let module = Module(unsafe { LoadLibraryExW(&HSTRING::from(path.as_os_str()), None, flags) }
                    .map_err(|e| format!("pdfium.dll could not be loaded from {} ({e})", dir.display()))?);
                let init = resolve!(module, "FPDF_InitLibrary", unsafe extern "system" fn());
                let api = Self {
                    $($field: resolve!(module, $symbol, $signature),)+
                    _module: module,
                };
                let mut users = USERS.lock().unwrap_or_else(|e| e.into_inner());
                if *users == 0 {
                    unsafe { init() };
                }
                *users += 1;
                Ok(api)
            }
        }
    };
}

pdfium_api! {
    destroy: unsafe extern "system" fn() = "FPDF_DestroyLibrary";
    load_custom: unsafe extern "system" fn(*mut FileAccess, *const c_char) -> FDoc = "FPDF_LoadCustomDocument";
    last_error: unsafe extern "system" fn() -> u32 = "FPDF_GetLastError";
    permissions: unsafe extern "system" fn(FDoc) -> u32 = "FPDF_GetDocPermissions";
    page_count: unsafe extern "system" fn(FDoc) -> i32 = "FPDF_GetPageCount";
    page_size: unsafe extern "system" fn(FDoc, i32, *mut SizeF) -> i32 = "FPDF_GetPageSizeByIndexF";
    load_page: unsafe extern "system" fn(FDoc, i32) -> FPage = "FPDF_LoadPage";
    close_page: unsafe extern "system" fn(FPage) = "FPDF_ClosePage";
    close_doc: unsafe extern "system" fn(FDoc) = "FPDF_CloseDocument";
    bitmap_create: unsafe extern "system" fn(i32, i32, i32, *mut c_void, i32) -> FBitmap = "FPDFBitmap_CreateEx";
    bitmap_destroy: unsafe extern "system" fn(FBitmap) = "FPDFBitmap_Destroy";
    render_bitmap: unsafe extern "system" fn(FBitmap, FPage, i32, i32, i32, i32, i32, i32) = "FPDF_RenderPageBitmap";
    render_dc: unsafe extern "system" fn(*mut c_void, FPage, i32, i32, i32, i32, i32, i32) -> i32 = "FPDF_RenderPage";
    meta_text: unsafe extern "system" fn(FDoc, *const c_char, *mut c_void, u32) -> u32 = "FPDF_GetMetaText";
    // Text
    text_load: unsafe extern "system" fn(FPage) -> FText = "FPDFText_LoadPage";
    text_close: unsafe extern "system" fn(FText) = "FPDFText_ClosePage";
    text_count: unsafe extern "system" fn(FText) -> i32 = "FPDFText_CountChars";
    text_unicode: unsafe extern "system" fn(FText, i32) -> u32 = "FPDFText_GetUnicode";
    text_count_rects: unsafe extern "system" fn(FText, i32, i32) -> i32 = "FPDFText_CountRects";
    text_rect: unsafe extern "system" fn(FText, i32, *mut f64, *mut f64, *mut f64, *mut f64) -> i32 = "FPDFText_GetRect";
    page_to_device: unsafe extern "system" fn(FPage, i32, i32, i32, i32, i32, f64, f64, *mut i32, *mut i32) -> i32 = "FPDF_PageToDevice";
    text_loose_box: unsafe extern "system" fn(FText, i32, *mut RectF) -> i32 = "FPDFText_GetLooseCharBox";
    // Links
    link_enumerate: unsafe extern "system" fn(FPage, *mut i32, *mut FLink) -> i32 = "FPDFLink_Enumerate";
    link_rect: unsafe extern "system" fn(FLink, *mut RectF) -> i32 = "FPDFLink_GetAnnotRect";
    link_dest: unsafe extern "system" fn(FDoc, FLink) -> FDest = "FPDFLink_GetDest";
    link_action: unsafe extern "system" fn(FLink) -> FAction = "FPDFLink_GetAction";
    action_type: unsafe extern "system" fn(FAction) -> u32 = "FPDFAction_GetType";
    action_dest: unsafe extern "system" fn(FDoc, FAction) -> FDest = "FPDFAction_GetDest";
    action_uri: unsafe extern "system" fn(FDoc, FAction, *mut c_void, u32) -> u32 = "FPDFAction_GetURIPath";
    dest_page: unsafe extern "system" fn(FDoc, FDest) -> i32 = "FPDFDest_GetDestPageIndex";
    dest_location: unsafe extern "system" fn(FDest, *mut i32, *mut i32, *mut i32, *mut f32, *mut f32, *mut f32) -> i32 = "FPDFDest_GetLocationInPage";
    web_load: unsafe extern "system" fn(FText) -> FWebLinks = "FPDFLink_LoadWebLinks";
    web_count: unsafe extern "system" fn(FWebLinks) -> i32 = "FPDFLink_CountWebLinks";
    web_url: unsafe extern "system" fn(FWebLinks, i32, *mut u16, i32) -> i32 = "FPDFLink_GetURL";
    web_count_rects: unsafe extern "system" fn(FWebLinks, i32) -> i32 = "FPDFLink_CountRects";
    web_rect: unsafe extern "system" fn(FWebLinks, i32, i32, *mut f64, *mut f64, *mut f64, *mut f64) -> i32 = "FPDFLink_GetRect";
    web_close: unsafe extern "system" fn(FWebLinks) = "FPDFLink_CloseWebLinks";
    // Bookmarks
    bm_first: unsafe extern "system" fn(FDoc, FBookmark) -> FBookmark = "FPDFBookmark_GetFirstChild";
    bm_next: unsafe extern "system" fn(FDoc, FBookmark) -> FBookmark = "FPDFBookmark_GetNextSibling";
    bm_title: unsafe extern "system" fn(FBookmark, *mut c_void, u32) -> u32 = "FPDFBookmark_GetTitle";
    bm_dest: unsafe extern "system" fn(FDoc, FBookmark) -> FDest = "FPDFBookmark_GetDest";
    bm_action: unsafe extern "system" fn(FBookmark) -> FAction = "FPDFBookmark_GetAction";
    // Interactive forms and printing
    form_type: unsafe extern "system" fn(FDoc) -> i32 = "FPDF_GetFormType";
    form_init: unsafe extern "system" fn(FDoc, *mut FormInfo) -> FForm = "FPDFDOC_InitFormFillEnvironment";
    form_exit: unsafe extern "system" fn(FForm) = "FPDFDOC_ExitFormFillEnvironment";
    form_after_load: unsafe extern "system" fn(FPage, FForm) = "FORM_OnAfterLoadPage";
    form_before_close: unsafe extern "system" fn(FPage, FForm) = "FORM_OnBeforeClosePage";
    ffl_draw: unsafe extern "system" fn(FForm, FBitmap, FPage, i32, i32, i32, i32, i32, i32) = "FPDF_FFLDraw";
    form_hl_color: unsafe extern "system" fn(FForm, i32, u32) = "FPDF_SetFormFieldHighlightColor";
    form_hl_alpha: unsafe extern "system" fn(FForm, u8) = "FPDF_SetFormFieldHighlightAlpha";
    form_mouse_move: unsafe extern "system" fn(FForm, FPage, i32, f64, f64) -> i32 = "FORM_OnMouseMove";
    form_mouse_down: unsafe extern "system" fn(FForm, FPage, i32, f64, f64) -> i32 = "FORM_OnLButtonDown";
    form_mouse_up: unsafe extern "system" fn(FForm, FPage, i32, f64, f64) -> i32 = "FORM_OnLButtonUp";
    form_key_down: unsafe extern "system" fn(FForm, FPage, i32, i32) -> i32 = "FORM_OnKeyDown";
    form_key_up: unsafe extern "system" fn(FForm, FPage, i32, i32) -> i32 = "FORM_OnKeyUp";
    form_char: unsafe extern "system" fn(FForm, FPage, i32, i32) -> i32 = "FORM_OnChar";
    form_kill_focus: unsafe extern "system" fn(FForm) -> i32 = "FORM_ForceToKillFocus";
    form_focused: unsafe extern "system" fn(FForm, *mut i32, *mut FAnnot) -> i32 = "FORM_GetFocusedAnnot";
    form_selected_text: unsafe extern "system" fn(FForm, FPage, *mut c_void, u32) -> u32 = "FORM_GetSelectedText";
    form_focused_text: unsafe extern "system" fn(FForm, FPage, *mut c_void, u32) -> u32 = "FORM_GetFocusedText";
    form_replace: unsafe extern "system" fn(FForm, FPage, *const u16) = "FORM_ReplaceSelection";
    form_select_all: unsafe extern "system" fn(FForm, FPage) -> i32 = "FORM_SelectAllText";
    form_undo: unsafe extern "system" fn(FForm, FPage) -> i32 = "FORM_Undo";
    form_redo: unsafe extern "system" fn(FForm, FPage) -> i32 = "FORM_Redo";
    // Printable FreeText annotations, kept separate from the page contents.
    signature_count: unsafe extern "system" fn(FDoc) -> i32 = "FPDF_GetSignatureCount";
    annot_create: unsafe extern "system" fn(FPage, i32) -> FAnnot = "FPDFPage_CreateAnnot";
    annot_remove: unsafe extern "system" fn(FPage, i32) -> i32 = "FPDFPage_RemoveAnnot";
    annot_index: unsafe extern "system" fn(FPage, FAnnot) -> i32 = "FPDFPage_GetAnnotIndex";
    annot_get_string: unsafe extern "system" fn(FAnnot, *const c_char, *mut u16, u32) -> u32 = "FPDFAnnot_GetStringValue";
    annot_string: unsafe extern "system" fn(FAnnot, *const c_char, *const u16) -> i32 = "FPDFAnnot_SetStringValue";
    annot_set_rect: unsafe extern "system" fn(FAnnot, *const RectF) -> i32 = "FPDFAnnot_SetRect";
    annot_flags: unsafe extern "system" fn(FAnnot) -> i32 = "FPDFAnnot_GetFlags";
    annot_set_flags: unsafe extern "system" fn(FAnnot, i32) -> i32 = "FPDFAnnot_SetFlags";
    annot_ap: unsafe extern "system" fn(FAnnot, i32, *const u16) -> i32 = "FPDFAnnot_SetAP";
    annot_field_type: unsafe extern "system" fn(FForm, FAnnot) -> i32 = "FPDFAnnot_GetFormFieldType";
    annot_field_flags: unsafe extern "system" fn(FForm, FAnnot) -> i32 = "FPDFAnnot_GetFormFieldFlags";
    annot_count: unsafe extern "system" fn(FPage) -> i32 = "FPDFPage_GetAnnotCount";
    annot_get: unsafe extern "system" fn(FPage, i32) -> FAnnot = "FPDFPage_GetAnnot";
    annot_close: unsafe extern "system" fn(FAnnot) = "FPDFPage_CloseAnnot";
    annot_subtype: unsafe extern "system" fn(FAnnot) -> i32 = "FPDFAnnot_GetSubtype";
    annot_rect: unsafe extern "system" fn(FAnnot, *mut RectF) -> i32 = "FPDFAnnot_GetRect";
    device_to_page: unsafe extern "system" fn(FPage, i32, i32, i32, i32, i32, i32, i32, *mut f64, *mut f64) -> i32 = "FPDF_DeviceToPage";
    save_copy: unsafe extern "system" fn(FDoc, *mut c_void, u32) -> i32 = "FPDF_SaveAsCopy";
    load_mem: unsafe extern "system" fn(*const c_void, usize, *const c_char) -> FDoc = "FPDF_LoadMemDocument64";
    flatten: unsafe extern "system" fn(FPage, i32) -> i32 = "FPDFPage_Flatten";
}

impl Drop for Api {
    fn drop(&mut self) {
        let mut users = USERS.lock().unwrap_or_else(|e| e.into_inner());
        *users -= 1;
        if *users == 0 {
            unsafe { (self.destroy)() };
        }
    }
}
