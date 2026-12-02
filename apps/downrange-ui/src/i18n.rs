//! Interface language. English strings are the keys, so a missing translation shows English
//! rather than nothing.
//!
//! What is translated: the dashboard pages, the tab row, the view and widget editors.
//! What is not: the health counters, the analysis panel and messages from the daemon. Those
//! strings are under test in `view` and stay in English for now.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// (code, name shown in the menu).
pub const LANGUAGES: [(&str, &str); 2] = [("en", "English"), ("ko", "한국어")];

static LANG: AtomicUsize = AtomicUsize::new(0);

pub fn set(code: &str) {
    LANG.store(LANGUAGES.iter().position(|l| l.0 == code).unwrap_or(0), Relaxed);
}

pub fn current() -> &'static str {
    LANGUAGES[LANG.load(Relaxed).min(LANGUAGES.len() - 1)].0
}

/// English, Korean.
const TABLE: &[(&str, &str)] = &[
    ("Plots", "플롯"),
    ("Limits", "한계값"),
    ("Attitude", "자세"),
    ("Ground track", "지상 궤적"),
    ("Trajectory", "궤적"),
    ("Orbit", "궤도"),
    ("no data", "데이터 없음"),
    ("no such channel", "없는 채널"),
    ("no attitude data", "자세 데이터 없음"),
    ("no position data", "위치 데이터 없음"),
    ("drag to turn, scroll to zoom", "드래그로 회전, 스크롤로 확대"),
    (
        "No new telemetry for more than 2 s. Values shown are the last received.",
        "2초 넘게 새 텔레메트리가 없습니다. 표시된 값은 마지막으로 받은 값입니다.",
    ),
    ("Save layout", "레이아웃 저장"),
    ("edit", "편집"),
    ("Layout", "레이아웃"),
    ("Edit this page (E)", "이 페이지 편집 (E)"),
    ("Done editing", "편집 완료"),
    ("View settings (V)", "보기 설정 (V)"),
    ("Pop out this page", "이 페이지를 새 창으로"),
    ("Choose clocks", "시계 선택"),
    ("Send feedback", "의견 보내기"),
    ("Wall display (W)", "벽면 표시 (W)"),
    ("poll", "점검"),
    ("Go / no-go poll", "진행/중단 점검"),
    ("New poll", "새 점검"),
    ("add widget", "위젯 추가"),
    ("add page", "페이지 추가"),
    ("light", "밝게"),
    ("dark", "어둡게"),
    ("ALARM", "경보"),
    ("warning", "주의"),
    ("All channels within limits", "모든 채널이 한계 이내"),
    ("View", "보기"),
    ("Top bar", "상단 바"),
    ("Health bar", "상태 바"),
    ("Page tabs", "페이지 탭"),
    ("Banners", "알림 줄"),
    ("Widget titles", "위젯 제목"),
    ("Hints", "도움말"),
    ("Let pages scroll", "페이지 스크롤 허용"),
    ("When space runs out", "공간이 부족할 때"),
    ("Left out to fit this window:", "창 크기에 맞추느라 빠진 위젯:"),
    ("next step", "다음 단계"),
    ("all steps", "전체 단계"),
    ("Procedure done", "절차 완료"),
    ("done", "완료"),
    ("Map imagery...", "지도 영상..."),
    ("Interface scale", "화면 배율"),
    ("Text size", "글자 크기"),
    ("Language", "언어"),
    ("Units", "단위"),
    ("as recorded", "기록된 대로"),
    ("metric", "미터법"),
    ("imperial", "야드파운드법"),
    ("Font file", "글꼴 파일"),
    ("Number font file", "숫자 글꼴 파일"),
    ("Time range", "시간 범위"),
    ("Vehicle", "기체"),
    ("Widget", "위젯"),
    ("Kind", "종류"),
    ("Title", "제목"),
    ("Channel", "채널"),
    ("Channels", "채널"),
    ("Columns", "열"),
    ("Rows", "행"),
    ("Unit", "단위"),
    ("delete", "삭제"),
    ("close", "닫기"),
    ("all", "전체"),
    ("Theme", "테마"),
    ("Corner radius", "모서리 둥글기"),
    ("Spacing", "간격"),
    ("Channel list", "채널 목록"),
    ("Analysis panel", "분석 패널"),
    ("apply", "적용"),
    ("3-D model file", "3D 모델 파일"),
    ("full screen", "전체 화면"),
    ("Page", "페이지"),
];

/// The string in the current language. Pass the English text.
pub fn tr(english: &'static str) -> &'static str {
    if LANG.load(Relaxed) == 1 {
        if let Some(row) = TABLE.iter().find(|r| r.0 == english) {
            return row.1;
        }
    }
    english
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_unique_and_translated() {
        for (i, row) in TABLE.iter().enumerate() {
            assert!(!row.1.trim().is_empty(), "{} has no translation", row.0);
            assert!(TABLE[..i].iter().all(|r| r.0 != row.0), "{} is listed twice", row.0);
        }
    }

    #[test]
    fn unknown_language_and_unknown_text_fall_back_to_english() {
        set("xx");
        assert_eq!(current(), "en");
        assert_eq!(tr("Plots"), "Plots");
        set("ko");
        assert_eq!(tr("Plots"), "플롯");
        assert_eq!(tr("not in the table"), "not in the table");
        set("en");
    }
}
