use super::*;
use crate::platform::windows_security::LocalAllocation;
use windows_sys::Win32::{
    Foundation::NO_ERROR,
    Security::{
        ACCESS_ALLOWED_ACE,
        Authorization::{ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT},
        DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl, SE_DACL_PROTECTED,
    },
};

#[test]
fn key_file_allows_only_the_current_sid_and_is_deleted_on_drop() {
    let key_file = write("test-only").unwrap();
    let path = key_file.to_path_buf();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "test-only\n");
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = null_mut();
    let mut dacl = null_mut();
    let mut flags = 0;
    let mut revision = 0;
    let mut ace = null_mut();
    let mut sid = null_mut();

    // SAFETY: All out pointers are writable and the file name is a terminated UTF-16 string.
    unsafe {
        assert_eq!(
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor,
            ),
            NO_ERROR
        );
        let _descriptor_owner = LocalAllocation::new(descriptor).unwrap();
        assert!(!dacl.is_null());
        assert_ne!(
            GetSecurityDescriptorControl(descriptor, &mut flags, &mut revision),
            0
        );
        assert_ne!(flags & SE_DACL_PROTECTED, 0);
        assert_eq!((*dacl).AceCount, 1);
        assert_ne!(GetAce(dacl, 0, &mut ace), 0);
        let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
        assert_eq!((*ace).Header.AceType, 0, "ACCESS_ALLOWED_ACE_TYPE");
        assert_ne!(
            ConvertSidToStringSidW(std::ptr::addr_of_mut!((*ace).SidStart).cast(), &mut sid),
            0
        );
        let _sid_owner = LocalAllocation::new(sid.cast()).unwrap();
        let length = (0..).take_while(|&index| *sid.add(index) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid, length));
        assert_eq!(sid, current_user_sid().unwrap());
    }

    drop(key_file);
    assert!(!path.exists());
}
