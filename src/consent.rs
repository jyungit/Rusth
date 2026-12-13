//! 显示已保存的凭据前，先用 Windows Hello 确认「坐在电脑前的人就是这台机器的用户」。
//!
//! DPAPI 只保证换 Windows 用户解不开密文，同一用户下的任何进程都能解。所以想让用户
//! 主动看明文时多一道闸：验证弹的是系统级 Windows Hello 对话框（PIN / 指纹 / 人脸），
//! 我们既看不到也存不住用户的 PIN，验证完全在系统内完成。
//!
//! 但这道闸是锦上添花，不是加密手段。这台机器压根没设置 PIN / 指纹时（没设备、账号没配、
//! 组策略关掉），不该因此就让人看不了自己存的密码：那种情况退回 DPAPI 直接解密，
//! 并把「跳过了 Hello」如实说出来。用户自己取消验证、或验证没过，才算失败。

/// 验证没过时的原因。`cancelled` 表示是用户自己关掉的，前端不该按错误钉住提示。
pub struct ConsentError {
    pub cancelled: bool,
    pub message: String,
}

impl ConsentError {
    fn rejected(message: impl Into<String>) -> Self {
        Self {
            cancelled: false,
            message: message.into(),
        }
    }

    fn cancelled(message: impl Into<String>) -> Self {
        Self {
            cancelled: true,
            message: message.into(),
        }
    }
}

/// 验证结果：要么真的验过了，要么这台机器根本没有 Windows Hello 可验。
#[derive(Debug, Clone)]
pub enum Consent {
    Verified,
    /// 没有 Windows Hello 可用，`reason` 是给用户看的原因说明。
    Unavailable(String),
}

/// 弹一次 Windows Hello 验证，`message` 会显示在系统对话框里。
#[cfg(windows)]
pub async fn verify(message: &str) -> Result<Consent, ConsentError> {
    use windows::core::HSTRING;
    use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    // WinRT 激活要求线程先初始化 COM。这条线程是 tokio 的工作线程，会被复用，
    // 重复初始化只是返回 S_FALSE；选 MTA 是因为完成回调由 WinRT 线程池投递，
    // 不依赖这条线程有没有消息泵。
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

    let verification = UserConsentVerifier::RequestVerificationAsync(&HSTRING::from(message))
        .map_err(|error| ConsentError::rejected(format!("无法启动 Windows Hello 验证：{error}")))?;
    let outcome = verification
        .await
        .map_err(|error| ConsentError::rejected(format!("Windows Hello 验证失败：{error}")))?;

    // 这些结果是 i32 包装的常量而不是真枚举，所以留一条兜底分支。
    match outcome {
        UserConsentVerificationResult::Verified => Ok(Consent::Verified),
        // 没设备、账号没配、策略禁用：重试也不会有变化，退回 DPAPI 并说明情况。
        UserConsentVerificationResult::DeviceNotPresent => Ok(Consent::Unavailable(
            "这台电脑没有可用的 Windows Hello 验证设备（PIN、指纹或人脸）".into(),
        )),
        UserConsentVerificationResult::NotConfiguredForUser => Ok(Consent::Unavailable(
            "当前 Windows 账号还没有设置 Windows Hello，可在「设置 → 账户 → 登录选项」里添加 PIN"
                .into(),
        )),
        UserConsentVerificationResult::DisabledByPolicy => Ok(Consent::Unavailable(
            "组策略已禁用 Windows Hello 身份验证".into(),
        )),
        // 自己关掉和次数用尽算「用户中止」，前端不钉红条。
        UserConsentVerificationResult::Canceled => {
            Err(ConsentError::cancelled("已取消验证，未显示凭据"))
        }
        UserConsentVerificationResult::RetriesExhausted => {
            Err(ConsentError::cancelled("验证尝试次数过多，已取消"))
        }
        // 设备被占用是暂时的，让用户过会儿再点。
        UserConsentVerificationResult::DeviceBusy => Err(ConsentError::rejected(
            "Windows Hello 验证设备正被占用，请稍后再试",
        )),
        _ => Err(ConsentError::rejected("Windows Hello 验证未通过")),
    }
}

#[cfg(not(windows))]
pub async fn verify(_message: &str) -> Result<Consent, ConsentError> {
    Err(ConsentError::rejected(
        "只有 Windows 版 Rusth 支持查看已保存的凭据",
    ))
}
