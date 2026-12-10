//! 界面文案本地化。英文原文作键，查表返回中文；未收录的原文返回。
//!
//! 只覆盖会显示给用户的句子。日志前缀、文件路径、格式串模板等不在此列。

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

// 界面语言：true 中文，false 英文。Slint 侧靠 select_bundled_translation 同步。
static LANG_ZH: AtomicBool = AtomicBool::new(true);

pub fn set_language(chinese: bool) {
    LANG_ZH.store(chinese, Ordering::Relaxed);
}

pub fn is_chinese() -> bool {
    LANG_ZH.load(Ordering::Relaxed)
}

fn dict() -> &'static HashMap<&'static str, &'static str> {
    static ZH: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    ZH.get_or_init(|| {
        let mut m = HashMap::new();
        let pairs: &[(&str, &str)] = &[
            // 状态与按钮
            ("Game not found", "未找到游戏"),
            ("Ready to play", "可以开玩"),
            ("Ready to install", "可以安装"),
            ("Setup required", "需要设置"),
            ("Update available", "有可用更新"),
            ("Launch in VR", "启动 VR 模式"),
            ("Uninstall", "卸载"),
            ("Install", "安装"),
            ("Reinstall", "重新安装"),
            ("Change", "更改"),
            ("Open", "打开"),
            ("Refresh", "刷新"),
            ("Cancel", "取消"),
            ("Close", "关闭"),
            ("Stop", "停止"),
            ("Setup", "设置"),
            ("News", "动态"),
            ("Addons", "附加组件"),
            ("Logs", "日志"),
            ("Games", "游戏"),
            ("Not installed", "未安装"),
            ("Installed", "已安装"),
            // EA app
            ("Titanfall 2 requires you to be signed into the EA app to play.", "Titanfall 2 需要登录 EA app 才能游玩。"),
            ("EA app not found. Launch Titanfall 2 once from Steam to install it and sign in, then press Refresh.",
             "未找到 EA app。请先从 Steam 启动一次 Titanfall 2 完成安装并登录，然后点刷新。"),
            ("Open EA app", "打开 EA app"),
            ("Launch from Steam", "从 Steam 启动"),
            // 步骤与提示
            ("Choose a game to continue", "请先选择游戏以继续"),
            ("Not found. Press Change and pick your Big Walk folder.", "未找到。点「更改」选择 Big Walk 文件夹。"),
            ("Not found. Press Change and pick your Titanfall 2 folder.", "未找到。点「更改」选择《泰坦陨落 2》文件夹。"),
            ("Not found. Install Titanfall 2 from Steam, then press Refresh.", "未找到。请先从 Steam 安装 Titanfall 2，然后点刷新。"),
            ("Not found. Install Titanfall 2 from Steam, then press Refresh", "未找到。请先从 Steam 安装 Titanfall 2，然后点刷新"),
            ("The mod loader Big Walk VR depends on.", "Big Walk VR 所依赖的 Mod 加载器。"),
            ("Remove MelonLoader", "移除 MelonLoader"),
            ("MelonLoader must be removed before Big Walk can launch.", "必须先移除 MelonLoader 才能启动 Big Walk。"),
            ("Play normally while seeing VR players' tracked movement", "正常游玩，同时看到 VR 玩家的手部追踪"),
            ("Launch Big Walk in VR, start SteamVR first", "以 VR 模式启动 Big Walk，请先开启 SteamVR"),
            ("Launch Big Walk in VR, start your VR runtime first", "以 VR 模式启动 Big Walk，请先启动 VR 运行环境"),
            ("Finish steps 1-3 first", "请先完成第 1-3 步"),
            ("Launch Titanfall 2 VR", "启动 Titanfall 2 VR"),
            ("Install Titanfall 2 VR first", "请先安装 Titanfall 2 VR"),
            ("Remove and install", "移除并安装"),
            ("Verify game files", "验证游戏文件"),
            ("Installing BepInEx will permanently remove MelonLoader and everything in its Mods, Plugins, and UserData folders.",
             "安装 BepInEx 将永久移除 MelonLoader 及其 Mods、Plugins、UserData 文件夹中的所有内容。"),
            // 进度与日志
            ("Downloading...", "正在下载…"),
            ("Installing...", "正在安装…"),
            ("Refreshing...", "正在刷新…"),
            ("Optimizing textures...", "正在优化贴图…"),
            ("Downloading BepInEx...", "正在下载 BepInEx…"),
            ("Installing BepInEx...", "正在安装 BepInEx…"),
            ("Launching Titanfall 2 VR...", "正在启动 Titanfall 2 VR…"),
            ("Starting Titanfall 2 VR...", "正在启动 Titanfall 2 VR…"),
            ("Launching Big Walk in VR", "正在以 VR 模式启动 Big Walk"),
            ("Launching Big Walk in Non-VR mode", "正在以非 VR 模式启动 Big Walk"),
            ("Make sure your VR runtime is running and your headset is connected.", "请确认 VR 运行环境已启动且头显已连接。"),
            ("Everything is up to date", "全部已是最新"),
            ("Titanfall 2 VR is running", "Titanfall 2 VR 正在运行"),
            ("Titanfall 2 VR removed", "Titanfall 2 VR 已移除"),
            ("BepInEx install failed", "BepInEx 安装失败"),
            ("Titanfall 2 VR install failed", "Titanfall 2 VR 安装失败"),
            ("Titanfall 2 VR uninstall failed", "Titanfall 2 VR 卸载失败"),
            ("Restore failed", "恢复失败"),
            ("Launch failed", "启动失败"),
            ("Uninstall failed", "卸载失败"),
            ("Texture optimization failed", "贴图优化失败"),
            ("Installer update failed", "安装器更新失败"),
            ("Couldn't open that", "无法打开"),
            ("Couldn't open the EA app", "无法打开 EA app"),
            ("Couldn't create the crash report", "无法创建崩溃报告"),
            ("Not supported on Standalone", "独立版不支持"),
            ("Settings load failed, using defaults: {error}", "设置加载失败，已使用默认值：{error}"),
            // 对话框
            ("Restore vanilla Big Walk", "恢复 Big Walk 原版"),
            ("Permanently removes every installed mod, BepInEx, and MelonLoader.", "将永久移除所有已安装的 Mod、BepInEx 与 MelonLoader。"),
            ("Restore vanilla", "恢复原版"),
            ("Removes the addon's files.", "移除该附加组件的文件。"),
            ("All mod files and configuration will be removed.", "所有 Mod 文件与配置都会被移除。"),
            ("Uninstall Titanfall 2 VR", "卸载 Titanfall 2 VR"),
            ("Removes the TF2VR profile, renamed launcher, and files owned by this installer.",
             "将移除 TF2VR 配置、重命名的启动器，以及本安装器创建的文件。"),
            ("Sign in to EA app", "登录 EA app"),
            ("Sign in and stay signed in so Titanfall 2 VR can start without asking in VR.",
             "请登录并保持登录，这样在 VR 中启动时不会再次询问。"),
            ("I'm signed in", "我已登录"),
            ("Detected apps running as admin", "检测到以管理员权限运行的程序"),
            ("Launch anyway", "仍然启动"),
            ("Allow access to the game folder", "允许访问游戏文件夹"),
            ("Titanfall 2 VR needs to write to {}. Windows will ask for permission once.",
             "Titanfall 2 VR 需要写入 {}。Windows 只会询问一次权限。"),
            ("the game folder needs write access.", "游戏文件夹需要写入权限。"),
            ("Doing one-time setup for this game version", "正在为此游戏版本进行一次性设置"),
            ("This can take a minute, please wait.", "可能需要一分钟，请稍候。"),
            ("Setup complete", "设置完成"),
            ("Crash report ready", "崩溃报告已就绪"),
            ("Create crash report", "创建崩溃报告"),
            ("Create report", "创建报告"),
            ("Update now", "立即更新"),
            ("Latest", "最新"),
            ("changelog", "更新日志"),
            ("Save found", "找到存档"),
            ("Incomplete save", "存档不完整"),
            ("Big Walk not found", "未找到 Big Walk"),
            ("Big Walk VR", "Big Walk VR"),
            // 长说明
            ("Verify Big Walk's game files in Steam before playing.", "游玩前请先在 Steam 中验证 Big Walk 的游戏文件。"),
            ("Big Walk VR unpacked the game's data. In Steam, right click Big Walk, then Properties > Installed Files > Verify integrity of game files before playing.",
             "Big Walk VR 解包了游戏数据。游玩前请在 Steam 中右键 Big Walk，选择「属性 > 已安装文件 > 验证游戏文件的完整性」。"),
            ("One time after a game update. This can take a minute.", "游戏更新后需执行一次，可能需要一分钟。"),
            ("Texture streaming needs about 6 GB free on the Big Walk drive. It turns on at the next launch with enough space.",
             "贴图流式加载需要 Big Walk 所在磁盘约 6 GB 可用空间，下次启动空间足够时会自动开启。"),
            ("Texture streaming is off until Big Walk VR supports this game update.",
             "在 Big Walk VR 支持此游戏更新前，贴图流式加载保持关闭。"),
            ("Titanfall 2 starts normally once to install the EA app. Sign in to EA, close the game, then press Refresh.",
             "请正常启动一次 Titanfall 2 以安装 EA app。登录 EA 后关闭游戏，再点刷新。"),
            ("Starting the EA app. Sign in if it asks, then Titanfall 2 starts.",
             "正在启动 EA app。如有提示请登录，随后 Titanfall 2 会自动启动。"),
            ("Titanfall 2 didn't start. Create a crash report and share it on Discord.",
             "Titanfall 2 未能启动。请创建崩溃报告并在 Discord 上分享。"),
            ("Launching Titanfall 2 from Steam. Sign in to EA when asked, close the game, then press Refresh.",
             "正在从 Steam 启动 Titanfall 2。提示时登录 EA，关闭游戏后点刷新。"),
            ("Installed mods stay in your games. Afterwards, remove it from your Steam library with Manage > Remove non-Steam game.",
             "已安装的 Mod 会保留在游戏中。之后可在 Steam 库中通过「管理 > 移除非 Steam 游戏」移除。"),
            ("Create a ZIP containing {contents}. Logs may contain personal or device details, so review them before sharing.",
             "创建一个包含 {contents} 的 ZIP。日志可能含个人或设备信息，分享前请先检查。"),
            ("The ZIP is selected in Explorer. You can send it in the #support channel on the Discord.",
             "已在资源管理器中选中该 ZIP。你可以发送到 Discord 的 #support 频道。"),
            ("VR may not start. Turn off \"Run this program as an administrator\" in Properties > Compatibility, then restart these apps.",
             "VR 可能无法启动。请在「属性 > 兼容性」中取消勾选「以管理员身份运行此程序」，然后重启这些程序。"),
        ];
        for (en, zh) in pairs {
            m.insert(*en, *zh);
        }
        m
    })
}

/// 查表；未收录的原文原样返回。
pub fn t(s: &'static str) -> &'static str {
    if !is_chinese() {
        return s;
    }
    dict().get(s).copied().unwrap_or(s)
}

/// 二选一：中文环境用 zh，否则用 en。用于 format! 模板这类无法查表的片段。
pub fn pick(en: &'static str, zh: &'static str) -> &'static str {
    if is_chinese() { zh } else { en }
}

/// 供 Slint 的 `@tr()` 使用：查到返回译文，查不到返回 None（Slint 回退原文）。
pub fn lookup(s: &str) -> Option<&'static str> {
    if !is_chinese() {
        return None;
    }
    dict().get(s).copied()
}

/// 更新日志正文随 manifest 下发，只能按版本号查表；未收录原样显示。
pub fn change_notes<'a>(version: &str, original: &'a str) -> &'a str {
    if !is_chinese() {
        return original;
    }
    match version {
        "1.0.33" => "为左手玩家加了一些实用功能，差点忘了，抱歉拖了这么久！\n\n\
变更：\n\
- 新增摇杆交换支持\n\
- 可交换跳跃/冲刺按键\n\
- Steam 现在应该能统计 VR 模式下的游戏时长",
        "1.0.32" => "重点：\n\
- 新增「无」转向选项\n\
- 调整了摇杆输入的计算方式，修复部分玩家无法蹬墙或无法全速行走的问题\n\
- 修复驾驶员 HUD 状态提示在 VR 中不显示的问题\n\
- 更多过场动画转为 VR，其中一个支持完整的 VR 交互",
        "1.0.29" => "所有测试功能正式稳定发布！\n\n\
重点：\n\
- 支持 Steam Frame！手指追踪 + 更新后的教学\n\
- 可自定义激光瞄准器！\n\
- 弹匣物理！可以抓取、投掷，或把弹匣从枪上打掉！\n\
- 枪械扳机动画与改进的手部姿势",
        "1.0.25" => "变更：\n\
- 新增对 Tick 与炸药包的支援\n\
- 修正双手持用弓、雷霆炮或电弧枪时的偏移\n\
- 修正浪人剑核心导致技能无法使用的问题\n\
- 修正 EPG 弹匣的抓取姿势",
        "1.0.24" => "迄今为止 TF2VR 最大的一次更新！\n\n\
重点：\n\
- 全新的头部驱动泰坦操作方案\n\
- 改进并统一了所有枪械的弹匣抓取姿势\n\
- 「闪烁抑制」图形设置，以极小的性能代价大幅减少锯齿\n\
- 大量其他打磨与错误修正！\n\n\
加入 Discord 查看完整更新日志！",
        _ => original,
    }
}

/// 公告标题与正文同理，按标题匹配。
pub fn news_title(title: &str) -> &str {
    if !is_chinese() {
        return title;
    }
    match title {
        "Multiplayer Open Beta has concluded" => "多人公开测试已结束",
        _ => title,
    }
}

pub fn news_notes<'a>(title: &str, original: &'a str) -> &'a str {
    if !is_chinese() {
        return original;
    }
    match title {
        "Multiplayer Open Beta has concluded" => "感谢大家的参与！超过 3500 名独立玩家登录体验了测试版！\
我还有大量平衡性调整和缺失功能要补，但多人模式会回来的！\n\n\
加入 Discord 了解更多详情，并填写多人模式反馈表！",
        _ => original,
    }
}
