use crate::model::{CoreError, Result};

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    pub fn protect(plaintext: &str) -> Result<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: plaintext.len() as u32,
            pbData: plaintext.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return Err(CoreError::Dpapi("CryptProtectData 加密失败".into()));
        }
        let result =
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
        unsafe { LocalFree(output.pbData as HLOCAL) };
        Ok(result)
    }

    pub fn unprotect(ciphertext: &[u8]) -> Result<String> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: ciphertext.len() as u32,
            pbData: ciphertext.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), 0, &mut output)
        };
        if ok == 0 || output.pbData.is_null() {
            return Err(CoreError::Dpapi(
                "CryptUnprotectData 解密失败；凭据可能属于其他 Windows 用户".into(),
            ));
        }
        let result =
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
        unsafe { LocalFree(output.pbData as HLOCAL) };
        String::from_utf8(result).map_err(|error| CoreError::Dpapi(error.to_string()))
    }
}

#[cfg(windows)]
pub fn protect(plaintext: &str) -> Result<String> {
    Ok(base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        windows::protect(plaintext)?,
    ))
}

#[cfg(windows)]
pub fn unprotect(ciphertext: &str) -> Result<String> {
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, ciphertext)?;
    windows::unprotect(&bytes)
}

#[cfg(not(windows))]
pub fn protect(_plaintext: &str) -> Result<String> {
    Err(CoreError::UnsupportedCredentialStorage)
}

#[cfg(not(windows))]
pub fn unprotect(_ciphertext: &str) -> Result<String> {
    Err(CoreError::UnsupportedCredentialStorage)
}
