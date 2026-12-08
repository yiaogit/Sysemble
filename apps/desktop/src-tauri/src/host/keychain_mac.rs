//! Credential values in the system keychain (M4 contract Q7 item 1; design
//! 0016 §2).
//!
//! One generic-password item per credential in the login keychain: service
//! `tech.sysemble.credential.<name>`, account `<name>`, usable only while
//! the Mac is unlocked and never synchronised to other devices. The value
//! goes from the settings field into the item and back out to the runtime
//! when a credential is attached; it is written into no file.

use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::data::{CFData, CFDataRef};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};

use sysemble_runtime::credential::store::Vault;

#[link(name = "Security", kind = "framework")]
#[allow(non_upper_case_globals)]
extern "C" {
    static kSecClass: CFStringRef;
    static kSecClassGenericPassword: CFStringRef;
    static kSecAttrService: CFStringRef;
    static kSecAttrAccount: CFStringRef;
    static kSecAttrLabel: CFStringRef;
    static kSecAttrAccessible: CFStringRef;
    static kSecAttrAccessibleWhenUnlockedThisDeviceOnly: CFStringRef;
    static kSecValueData: CFStringRef;
    static kSecReturnData: CFStringRef;
    static kSecMatchLimit: CFStringRef;
    static kSecMatchLimitOne: CFStringRef;

    fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> i32;
    fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> i32;
    fn SecItemDelete(query: CFDictionaryRef) -> i32;
}

const OK: i32 = 0;
const NOT_FOUND: i32 = -25300;

/// The prefix of every item's service name.
pub const SERVICE_PREFIX: &str = "tech.sysemble.credential.";

pub struct Keychain;

fn key(name: CFStringRef) -> CFType {
    // The constants are owned by the framework; the wrapper retains them.
    unsafe { CFString::wrap_under_get_rule(name) }.as_CFType()
}

/// The attributes that name one item: its class, service and account.
fn naming(name: &str) -> Vec<(CFType, CFType)> {
    unsafe {
        vec![
            (key(kSecClass), key(kSecClassGenericPassword)),
            (
                key(kSecAttrService),
                CFString::new(&format!("{SERVICE_PREFIX}{name}")).as_CFType(),
            ),
            (key(kSecAttrAccount), CFString::new(name).as_CFType()),
        ]
    }
}

fn dictionary(pairs: &[(CFType, CFType)]) -> CFDictionary<CFType, CFType> {
    CFDictionary::from_CFType_pairs(pairs)
}

/// What the keychain's answer means, in words, without the value.
fn refused(what: &str, status: i32) -> String {
    let why = match status {
        -128 => "the request was cancelled",
        -25293 => "access was not allowed",
        -25308 => "the keychain is locked or cannot ask now",
        -25299 => "an item of that name is there already",
        -34018 => "this build of the app may not use the keychain",
        _ => "the keychain refused",
    };
    format!("cannot {what} the credential in the keychain: {why} (status {status})")
}

impl Vault for Keychain {
    fn put(&self, name: &str, value: &[u8]) -> Result<(), String> {
        // An item left by an earlier registration of the same name is
        // replaced: the names file is what says what is registered.
        let status = unsafe { SecItemDelete(dictionary(&naming(name)).as_concrete_TypeRef()) };
        if status != OK && status != NOT_FOUND {
            return Err(refused("replace", status));
        }
        let mut pairs = naming(name);
        unsafe {
            pairs.push((
                key(kSecAttrLabel),
                CFString::new(&format!("Sysemble credential {name}")).as_CFType(),
            ));
            pairs.push((
                key(kSecAttrAccessible),
                key(kSecAttrAccessibleWhenUnlockedThisDeviceOnly),
            ));
            pairs.push((key(kSecValueData), CFData::from_buffer(value).as_CFType()));
        }
        let status = unsafe {
            SecItemAdd(
                dictionary(&pairs).as_concrete_TypeRef(),
                std::ptr::null_mut(),
            )
        };
        if status == OK {
            Ok(())
        } else {
            Err(refused("keep", status))
        }
    }

    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let mut pairs = naming(name);
        unsafe {
            pairs.push((key(kSecReturnData), CFBoolean::true_value().as_CFType()));
            pairs.push((key(kSecMatchLimit), key(kSecMatchLimitOne)));
        }
        let mut found: CFTypeRef = std::ptr::null();
        let status =
            unsafe { SecItemCopyMatching(dictionary(&pairs).as_concrete_TypeRef(), &mut found) };
        match status {
            OK if !found.is_null() => {
                // Returned to us with a +1 count: the wrapper releases it.
                let data = unsafe { CFData::wrap_under_create_rule(found as CFDataRef) };
                Ok(Some(data.bytes().to_vec()))
            }
            OK | NOT_FOUND => Ok(None),
            other => Err(refused("read", other)),
        }
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        let status = unsafe { SecItemDelete(dictionary(&naming(name)).as_concrete_TypeRef()) };
        match status {
            OK | NOT_FOUND => Ok(()),
            other => Err(refused("remove", other)),
        }
    }
}
