//! What real fonts paint: lines in scripts the hand font lacks, with the width GPUI shaped each
//! to in the hand face at size 20 on Linux, noto-fonts 2026.12.01 painting the fallback.

/// How far a line's measured width may stray from its painted one.
pub const TOLERANCE: f32 = 0.15;

/// A script, a line in it, and the line's painted width.
pub const PAINTED: [(&str, &str, f32); 24] = [
    ("Arabic", "مرحبا بالعالم", 99.2),
    ("Arabic", "مرحبا paypal مرحبا", 159.8),
    ("Arabic", "واجهة المستخدم", 132.4),
    (
        "Arabic",
        "يولد جميع الناس أحرارا متساوين في الكرامة والحقوق",
        428.7,
    ),
    ("Hebrew", "שלום עולם טוב", 132.6),
    ("Hebrew", "מסד הנתונים הראשי", 174.3),
    ("Hebrew", "שָׁלוֹם עוֹלָם", 94.5),
    ("Devanagari", "नमस्ते दुनिया", 93.9),
    ("Devanagari", "मुख्य डेटाबेस", 94.2),
    ("Devanagari", "उपयोगकर्ता इंटरफ़ेस", 147.3),
    ("Thai", "สวัสดีชาวโลก", 103.4),
    ("Thai", "ฐานข้อมูลหลัก", 112.6),
    ("Thai", "ชำระเงินแล้วหรือยัง", 151.8),
    ("Bengali", "হ্যালো বিশ্ব", 99.3),
    ("Gujarati", "હેલો વિશ્વ", 73.1),
    ("Gurmukhi", "ਸਤਿ ਸ੍ਰੀ ਅਕਾਲ", 106.5),
    ("Telugu", "గొప్ప ప్రపంచం", 109.3),
    ("Kannada", "ನಮಸ್ಕಾರ ಜಗತ್ತು", 134.5),
    ("Lao", "ສະບາຍດີຊາວໂລກ", 124.8),
    ("Myanmar", "မင်္ဂလာပါကမ္ဘာလောက", 188.9),
    ("Khmer", "សួស្តីពិភពលោក", 118.0),
    ("Ethiopic", "ሰላም ልዑል ሁሉም ሰው", 179.9),
    ("Armenian", "Բարեւ աշխարհ", 157.3),
    ("Georgian", "გამარჯობა მსოფლიო", 226.7),
];
