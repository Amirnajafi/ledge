//! Telegram's TinyASR: small models that each know a few languages and write while you speak. One file per
//! group of languages, from a pinned revision of https://huggingface.co/TelegramMessenger/TinyASR.

use super::models::{Kind, Model};

const fn tiny(id: &'static str, archive: &'static str, sha256: &'static str, bytes: u64, languages: &'static [&'static str]) -> Model {
    Model { id, name: "TinyASR", maker: "Telegram", about: "Very small and instant", kind: Kind::Tiny, archive, sha256, bytes, languages }
}

/// The codes are the ones the model file knows its languages by; the first is the usual one.
#[rustfmt::skip]
pub const PACKS: [Model; 37] = [
    tiny("tiny-en-ru-uk", "en-ru-uk.tzf.gz", "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53", 33400935, &["en", "ru", "uk"]),
    tiny("tiny-en-es-it-pt", "en-es-it-pt.tzf.gz", "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20", 32201841, &["es", "it", "pt"]),
    tiny("tiny-fr-de", "fr-de.tzf.gz", "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226", 32274593, &["fr", "de"]),
    tiny("tiny-pl-cs-sk", "pl-cs-sk.tzf.gz", "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd", 31813763, &["pl", "cs", "sk"]),
    tiny("tiny-nl-sv-no-da-is-af", "nl-sv-no-da-is-af.tzf.gz", "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234", 38278216, &["nl", "sv", "no-Bokmål", "no-Nynorsk", "da", "is", "af"]),
    tiny("tiny-ro-sq", "ro-sq.tzf.gz", "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91", 36809390, &["ro", "sq"]),
    tiny("tiny-hu-fi-et", "hu-fi-et.tzf.gz", "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353", 37774766, &["hu", "fi", "et"]),
    tiny("tiny-el", "el.tzf.gz", "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361", 35845004, &["el"]),
    tiny("tiny-bg-sr-hr-bs-sl-mk", "bg-sr-hr-bs-sl-mk.tzf.gz", "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189", 36792910, &["bg", "sr", "sr-Latn", "hr", "bs", "sl", "mk"]),
    tiny("tiny-be", "be.tzf.gz", "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744", 36771925, &["be"]),
    tiny("tiny-lt-lv", "lt-lv.tzf.gz", "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991", 36807639, &["lt", "lv"]),
    tiny("tiny-hi-mr-ur", "hi-mr-ur.tzf.gz", "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed", 31845582, &["hi", "hi-Deva", "mr", "mr-Deva", "ur"]),
    tiny("tiny-bn", "bn.tzf.gz", "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791", 35834382, &["bn"]),
    tiny("tiny-gu-bn-pa-si-or-as", "gu-bn-pa-si-or-as.tzf.gz", "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d", 38290793, &["gu", "pa", "si", "or", "as"]),
    tiny("tiny-ta-te-kn-ml", "ta-te-kn-ml.tzf.gz", "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853", 38749394, &["ta", "te", "kn", "ml"]),
    tiny("tiny-zh", "zh.tzf.gz", "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59", 37248428, &["zh-Hans", "zh-Hant"]),
    tiny("tiny-ja", "ja.tzf.gz", "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7", 38764152, &["ja", "ja-Hira", "ja-Kana"]),
    tiny("tiny-yue", "yue.tzf.gz", "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e", 39728127, &["yue"]),
    tiny("tiny-ko", "ko.tzf.gz", "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0", 37771646, &["ko"]),
    tiny("tiny-ar", "ar.tzf.gz", "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3", 31288180, &["ar", "ar-EG", "ar-Levantine", "ar-Gulf", "ar-IQ", "ar-MA", "ar-DZ", "ar-TN", "ar-LY", "ar-SD", "ar-YE", "ar-MR"]),
    tiny("tiny-fa", "fa.tzf.gz", "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f", 35815690, &["fa"]),
    tiny("tiny-am", "am.tzf.gz", "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827", 36730123, &["am"]),
    tiny("tiny-ku", "ku.tzf.gz", "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8", 36787158, &["ku-Kurmanji", "ku-Sorani"]),
    tiny("tiny-he", "he.tzf.gz", "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365", 37799563, &["he"]),
    tiny("tiny-id-ms", "id-ms.tzf.gz", "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac", 31307736, &["id", "ms"]),
    tiny("tiny-vi", "vi.tzf.gz", "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe", 36794068, &["vi"]),
    tiny("tiny-th-lo", "th-lo.tzf.gz", "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8", 36804870, &["th", "lo"]),
    tiny("tiny-my", "my.tzf.gz", "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce", 35838550, &["my"]),
    tiny("tiny-en-km", "en-km.tzf.gz", "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590", 30127841, &["km"]),
    tiny("tiny-tr-az", "tr-az.tzf.gz", "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78", 31313496, &["tr", "az"]),
    tiny("tiny-uz", "uz.tzf.gz", "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546", 34192838, &["uz-Latn", "uz-Latin-Russian", "uz-Cyrl"]),
    tiny("tiny-kk-ky", "kk-ky.tzf.gz", "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12", 37766858, &["kk", "ky"]),
    tiny("tiny-tg", "tg.tzf.gz", "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69", 36742394, &["tg"]),
    tiny("tiny-tk", "tk.tzf.gz", "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967", 36778359, &["tk"]),
    tiny("tiny-mn", "mn.tzf.gz", "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295", 36715471, &["mn"]),
    tiny("tiny-tt-ba", "tt-ba.tzf.gz", "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052", 37754681, &["tt", "ba"]),
    tiny("tiny-ka-hy", "ka-hy.tzf.gz", "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b", 36813389, &["ka", "hy"]),
];
