//! Session configuration types shared between frontends and `wetype-backend`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoublePinSolution {
    #[default]
    Sogou,
    Microsoft,
    Xiaohe,
    PinyinJiajia,
    Ziranma,
    Ziguang,
    SmartAbc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SmartCorrection {
    pub shift_key: bool,
    pub exchange: bool,
    pub keyboard_neighbour: bool,
    pub insert_at_middle: bool,
    pub skip: bool,
}

impl Default for SmartCorrection {
    fn default() -> Self {
        Self {
            shift_key: true,
            exchange: true,
            keyboard_neighbour: true,
            insert_at_middle: true,
            skip: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FuzzyPinyin {
    pub nl: bool,
    pub rl: bool,
    pub hf: bool,
    pub gk: bool,
    pub an_ang: bool,
    pub ian_iang: bool,
    pub uan_uang: bool,
    pub c_ch: bool,
    pub s_sh: bool,
    pub z_zh: bool,
    pub hui_fei: bool,
    pub en_eng: bool,
    pub in_ing: bool,
    pub on_ong: bool,
    pub huang_wang: bool,
    pub un_ong: bool,
    pub un_iong: bool,
    pub an_ai: bool,
    pub eng_ong: bool,
}

impl Default for FuzzyPinyin {
    fn default() -> Self {
        Self {
            nl: false,
            rl: false,
            hf: false,
            gk: false,
            an_ang: false,
            ian_iang: false,
            uan_uang: false,
            c_ch: false,
            s_sh: false,
            z_zh: false,
            hui_fei: false,
            en_eng: true,
            in_ing: true,
            on_ong: true,
            huang_wang: false,
            un_ong: false,
            un_iong: false,
            an_ai: false,
            eng_ong: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalEmojiConfig {
    pub wechat_emoji: bool,
    pub normal_emoji: bool,
    pub kaomoji: bool,
    pub emoji_plus: bool,
    pub emoji_in_user_dict: bool,
    pub symbol_emoji: bool,
}

impl Default for LocalEmojiConfig {
    fn default() -> Self {
        Self {
            wechat_emoji: false,
            normal_emoji: true,
            kaomoji: false,
            emoji_plus: false,
            emoji_in_user_dict: true,
            symbol_emoji: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WubiSolution {
    #[default]
    Wubi86,
    Wubi98,
    NewCentury,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WubiConfig {
    pub solution: WubiSolution,
    /// Allow mixed pinyin input alongside Wubi codes.
    pub enable_pinyin: bool,
    /// Automatically commit when a 4-code input has a unique candidate.
    pub emit_unique: bool,
    /// Automatically commit the top 4-code candidate when a 5th code key is typed.
    pub emit_next_rune: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PinyinConfig {
    pub smart_correction: SmartCorrection,
    pub fuzzy_pinyin: FuzzyPinyin,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DoublePinConfig {
    pub solution: DoublePinSolution,
    pub smart_correction: SmartCorrection,
    pub fuzzy_pinyin: FuzzyPinyin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputMethod {
    Pinyin(PinyinConfig),
    DoublePin(DoublePinConfig),
    Wubi(WubiConfig),
}

impl Default for InputMethod {
    fn default() -> Self {
        Self::Pinyin(PinyinConfig::default())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionConfig {
    pub emoji: LocalEmojiConfig,
    pub disable_user_dict: bool,
    pub traditional: bool,
    pub calendar_en_alias: bool,
    pub app_name: String,
    pub input_method: InputMethod,
}
