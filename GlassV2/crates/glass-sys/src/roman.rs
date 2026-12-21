//! Local script conversion with the ICU library provided by Windows.
//! The transliterator stays on its worker thread and receives no track metadata.
use std::ffi::c_void;
#[link(name = "icu", kind = "raw-dylib")]
unsafe extern "C" {
    fn utrans_openU(
        id: *const u16,
        len: i32,
        direction: i32,
        rules: *const u16,
        rules_len: i32,
        parse: *mut c_void,
        error: *mut i32,
    ) -> *mut c_void;
    fn utrans_transUChars(
        handle: *const c_void,
        text: *mut u16,
        len: *mut i32,
        cap: i32,
        start: i32,
        limit: *mut i32,
        error: *mut i32,
    );
    fn utrans_close(handle: *mut c_void);
}
pub struct Roman(std::ptr::NonNull<c_void>);
impl Roman {
    pub fn open() -> Option<Self> {
        let id: Vec<u16> = "Any-Latin; Latin-ASCII".encode_utf16().collect();
        let mut err = 0;
        // SAFETY: explicit ID length, optional rules and parse diagnostics unused.
        let h = unsafe {
            utrans_openU(
                id.as_ptr(),
                id.len() as i32,
                0,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                &mut err,
            )
        };
        let t = Self(std::ptr::NonNull::new(h)?);
        (err <= 0).then_some(t)
    }
    pub fn convert(&mut self, s: &str) -> Option<String> {
        if s.is_ascii() {
            return Some(s.to_owned());
        }
        if s.len() > 8192 {
            return None;
        }
        if !s.chars().any(indic_or_arabic) {
            return self.icu(s);
        }
        // Keep mixed-script punctuation and spaces exactly where they were.
        let mut out = String::new();
        let mut rest = s;
        while !rest.is_empty() {
            let word = rest.starts_with(indic_or_arabic);
            let end = rest
                .find(|c| indic_or_arabic(c) != word)
                .unwrap_or(rest.len());
            let part = &rest[..end];
            rest = &rest[end..];
            if let Some(common) = reading(part) {
                out.push_str(common);
            } else if part.is_ascii() {
                out.push_str(part);
            } else {
                let mut latin = self.icu(part)?;
                // Hindi normally drops the final inherent vowel, never a written matra.
                if part.ends_with(|c| matches!(c, 'क'..='ह'))
                    && latin.ends_with('a')
                    && part.chars().count() > 1
                {
                    latin.pop();
                }
                out.push_str(&latin);
            }
        }
        Some(out)
    }
    fn icu(&mut self, s: &str) -> Option<String> {
        let mut buf: Vec<u16> = s.encode_utf16().collect();
        let mut len = buf.len() as i32;
        let mut limit = len;
        buf.resize(buf.len() * 12 + 64, 0);
        let mut err = 0;
        // SAFETY: owned ICU handle, exclusive access to the full buffer, lengths in UTF-16 units.
        unsafe {
            utrans_transUChars(
                self.0.as_ptr(),
                buf.as_mut_ptr(),
                &mut len,
                buf.len() as i32,
                0,
                &mut limit,
                &mut err,
            );
        }
        if err > 0 {
            return None;
        }
        String::from_utf16(buf.get(..usize::try_from(len).ok()?)?).ok()
    }
}
fn indic_or_arabic(c: char) -> bool {
    matches!(c,'\u{0900}'..='\u{0963}'|'\u{0620}'..='\u{065f}'|'\u{0670}'..='\u{06d3}')
}
// Conventional Roman spellings for common words where ICU loses vowel
// length or short vowels are unwritten. Unknown words still use ICU.
fn reading(word: &str) -> Option<&'static str> {
    Some(match word {
        "उसकी" | "اسکی" => "uski",
        "उसका" | "اسکا" => "uska",
        "उसके" | "اسکے" => "uske",
        "आँखों" | "आंखों" | "آنکھوں" => "aankhon",
        "आँख" | "आंख" | "آنکھ" => "aankh",
        "आंखें" | "आँखें" | "آنکھیں" => "aankhein",
        "बातों" | "باتوں" => "baaton",
        "काजल" | "کاجل" => "kaajal",
        "फैला" | "پھیلا" => "phaila",
        "में" => "mein",
        "कोई" | "کوئی" => "koi",
        "सपनों" | "سپنوں" => "sapnon",
        "आसमान" | "آسمان" => "aasman",
        "साँसों" | "सांसों" | "سانسوں" => "saanson",
        "उनकी" => "unki",
        "हमारा" | "ہمارا" => "hamara",
        "तुम्हारी" | "تمہاری" => "tumhari",
        "तुम्हारा" | "تمہارا" => "tumhara",
        "मुझको" => "mujhko",
        "तुझको" => "tujhko",
        "वाला" | "والا" => "wala",
        "वालों" | "والوں" => "walon",
        "जाने" | "جانے" => "jaane",
        "कभी" | "کبھی" => "kabhi",
        "कहाँ" | "कहां" | "کہاں" => "kahaan",
        "यहाँ" | "यहां" | "یہاں" => "yahaan",
        "हाँ" | "हां" | "ہاں" => "haan",
        "चाँद" | "चांद" | "چاند" => "chaand",
        "दिलों" | "دلوں" => "dilon",
        "सुनो" | "سنو" => "suno",
        "कैसे" | "کیسے" => "kaise",
        "जैसे" | "جیسے" => "jaise",
        "दुनिया" | "دنیا" => "duniya",
        "खुद" | "ख़ुद" | "خود" => "khud",
        "दिन" | "دن" => "din",
        "मिल" | "مل" => "mil",
        "एक" | "ایک" => "ek",
        "कुछ" | "کچھ" => "kuch",
        "मुझसे" => "mujhse",
        "तुमसे" => "tumse",
        "मैं" | "میں" => "main",
        "मेरा" | "میرا" => "mera",
        "मेरी" | "میری" => "meri",
        "मेरे" | "میرے" => "mere",
        "तुम" | "تم" => "tum",
        "तू" | "تو" => "tu",
        "तेरा" | "تیرا" => "tera",
        "तेरी" | "تیری" => "teri",
        "तेरे" | "تیرے" => "tere",
        "दिल" | "دل" => "dil",
        "प्यार" | "پیار" => "pyaar",
        "इश्क़" | "इश्क" | "عشق" => "ishq",
        "है" | "ہے" => "hai",
        "हैं" | "ہیں" => "hain",
        "हूँ" | "हूं" | "ہوں" => "hoon",
        "नहीं" | "نہیں" => "nahi",
        "क्या" | "کیا" => "kya",
        "क्यों" | "کیوں" => "kyun",
        "हम" | "ہم" => "hum",
        "ये" | "یہ" => "ye",
        "वो" | "وہ" => "woh",
        "और" | "اور" => "aur",
        "की" | "کی" => "ki",
        "को" | "کو" => "ko",
        "से" | "سے" => "se",
        "रात" | "رات" => "raat",
        "बात" | "بات" => "baat",
        "साथ" | "ساتھ" => "saath",
        "याद" | "یاد" => "yaad",
        "मुझे" | "مجھے" => "mujhe",
        "तुझे" | "تجھے" => "tujhe",
        "ख़्वाब" | "ख्वाब" | "خواب" => "khwaab",
        "ज़िंदगी" | "زندگی" => "zindagi",
        "मोहब्बत" | "محبت" => "mohabbat",
        "ख़ुशी" | "خوشی" => "khushi",
        "हो" | "ہو" => "ho",
        "भी" | "بھی" => "bhi",
        "आप" | "آپ" => "aap",
        _ => return None,
    })
}
#[test]
fn natural_readings_keep_punctuation() {
    let mut roman = Roman::open().expect("Windows ICU");
    assert_eq!(
        roman.convert("दिल, प्यार! دل").as_deref(),
        Some("dil, pyaar! dil")
    );
    assert_eq!(roman.convert("है / نہیں").as_deref(), Some("hai / nahi"));
}
impl Drop for Roman {
    fn drop(&mut self) {
        // SAFETY: the only owner of a handle returned by utrans_openU.
        unsafe {
            utrans_close(self.0.as_ptr());
        }
    }
}
