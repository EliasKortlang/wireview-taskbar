//! The real serial port and finding the WireView's port, straight through Windows.

use crate::device::{Opener, Port, PortError};
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Devices::Communication::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Registry::*;

pub struct SerialPort(HANDLE);

impl Drop for SerialPort {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl SerialPort {
    /// Opens a port at 115200 baud, 8 data bits, no parity, one stop bit, no handshake.
    pub fn open(name: &str) -> Result<SerialPort, PortError> {
        let path = HSTRING::from(format!(r"\\.\{name}"));
        let handle = unsafe {
            CreateFileW(
                &path,
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .map_err(|e| if e.code() == ERROR_ACCESS_DENIED.to_hresult() { PortError::Busy } else { PortError::Gone })?;
        let port = SerialPort(handle);
        unsafe {
            let mut dcb = DCB { DCBlength: std::mem::size_of::<DCB>() as u32, ..Default::default() };
            GetCommState(port.0, &mut dcb).map_err(|_| PortError::Gone)?;
            dcb.BaudRate = 115200;
            dcb.ByteSize = 8;
            dcb.Parity = NOPARITY;
            dcb.StopBits = ONESTOPBIT;
            dcb._bitfield = 1; // binary mode only: no flow control, DTR and RTS off
            SetCommState(port.0, &dcb).map_err(|_| PortError::Gone)?;
        }
        Ok(port)
    }

    fn set_read_timeout(&self, ms: u32) -> Result<(), PortError> {
        let timeouts = COMMTIMEOUTS {
            ReadIntervalTimeout: 0,
            ReadTotalTimeoutMultiplier: 0,
            ReadTotalTimeoutConstant: ms.max(1),
            WriteTotalTimeoutMultiplier: 0,
            WriteTotalTimeoutConstant: 1000,
        };
        unsafe { SetCommTimeouts(self.0, &timeouts) }.map_err(|_| PortError::Gone)
    }
}

impl Port for SerialPort {
    fn discard_input(&mut self) {
        unsafe {
            let _ = PurgeComm(self.0, PURGE_RXCLEAR | PURGE_RXABORT);
        }
    }

    fn write(&mut self, byte: u8) -> Result<(), PortError> {
        self.set_read_timeout(1000)?;
        let mut written = 0u32;
        unsafe { WriteFile(self.0, Some(&[byte]), Some(&mut written), None) }.map_err(|_| PortError::Gone)?;
        if written == 1 { Ok(()) } else { Err(PortError::Timeout) }
    }

    fn read_exact(&mut self, count: usize, timeout: Duration) -> Result<Vec<u8>, PortError> {
        let mut buffer = vec![0u8; count];
        let deadline = Instant::now() + timeout;
        let mut filled = 0;
        while filled < count {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(PortError::Timeout);
            }
            self.set_read_timeout(left.as_millis() as u32)?;
            let mut read = 0u32;
            unsafe { ReadFile(self.0, Some(&mut buffer[filled..]), Some(&mut read), None) }
                .map_err(|_| PortError::Gone)?;
            filled += read as usize;
        }
        Ok(buffer)
    }
}

/// Opens real ports; candidates are the ports of the WireView's USB chip
/// (STM32 virtual COM port, VID 0483 / PID 5740) that are currently present.
pub struct SystemPorts;

impl Opener for SystemPorts {
    fn open(&mut self, name: &str) -> Result<Box<dyn Port>, PortError> {
        Ok(Box::new(SerialPort::open(name)?))
    }

    fn candidates(&mut self) -> Vec<String> {
        let present = present_ports();
        let mut result = Vec::new();
        let usb = r"SYSTEM\CurrentControlSet\Enum\USB\VID_0483&PID_5740";
        for instance in subkeys(HKEY_LOCAL_MACHINE, usb) {
            let key = format!(r"{usb}\{instance}\Device Parameters");
            if let Some(port) = read_string(HKEY_LOCAL_MACHINE, &key, "PortName") {
                if present.iter().any(|p| p.eq_ignore_ascii_case(&port)) && !result.contains(&port) {
                    result.push(port);
                }
            }
        }
        result
    }
}

/// Ports Windows currently lists (the same list Device Manager uses).
fn present_ports() -> Vec<String> {
    let mut ports = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, &HSTRING::from(r"HARDWARE\DEVICEMAP\SERIALCOMM"), 0, KEY_READ, &mut key)
            .is_err()
        {
            return ports;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            let mut data = [0u16; 64];
            let mut data_len = (data.len() * 2) as u32;
            let mut kind = 0u32;
            let status = RegEnumValueW(
                key,
                i,
                windows::core::PWSTR(name.as_mut_ptr()),
                &mut name_len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr() as *mut u8),
                Some(&mut data_len),
            );
            if status.is_err() {
                break;
            }
            if kind == REG_SZ.0 {
                ports.push(from_wide(&data[..(data_len as usize / 2)]));
            }
        }
        let _ = RegCloseKey(key);
    }
    ports
}

pub fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut names = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), 0, KEY_READ, &mut key).is_err() {
            return names;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, windows::core::PWSTR(name.as_mut_ptr()), &mut len, None, windows::core::PWSTR::null(), None, None)
                .is_err()
            {
                break;
            }
            names.push(from_wide(&name[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    names
}

pub fn read_string(root: HKEY, path: &str, value: &str) -> Option<String> {
    let mut data = [0u16; 1024];
    let mut len = (data.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(path),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
        .ok()
        .ok()?;
    }
    Some(from_wide(&data[..(len as usize / 2)]))
}

pub fn from_wide(s: &[u16]) -> String {
    let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

