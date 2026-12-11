//! Own bindings to the exported il2cpp C API of GameAssembly.dll, resolved by name.

use crate::win::*;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};

pub type Ptr = *mut c_void;

macro_rules! api {
    ($( $name:ident : fn($($arg:ty),*) -> $ret:ty ; )*) => {
        #[allow(non_snake_case)]
        pub struct Api {
            pub module: HMODULE,
            $( pub $name: unsafe extern "C" fn($($arg),*) -> $ret, )*
        }
        impl Api {
            /// Resolves every function; returns the list of missing names on failure.
            pub unsafe fn load(module: HMODULE) -> Result<Api, Vec<&'static str>> {
                let mut missing = Vec::new();
                $(
                    let $name = GetProcAddress(module, concat!(stringify!($name), "\0").as_ptr());
                    if $name.is_null() { missing.push(stringify!($name)); }
                )*
                if !missing.is_empty() { return Err(missing); }
                Ok(Api { module, $( $name: std::mem::transmute::<*const c_void, unsafe extern "C" fn($($arg),*) -> $ret>($name), )* })
            }
        }
    };
}

api! {
    il2cpp_domain_get: fn() -> Ptr;
    il2cpp_domain_get_assemblies: fn(Ptr, *mut usize) -> *const Ptr;
    il2cpp_assembly_get_image: fn(Ptr) -> Ptr;
    il2cpp_image_get_name: fn(Ptr) -> *const c_char;
    il2cpp_class_from_name: fn(Ptr, *const c_char, *const c_char) -> Ptr;
    il2cpp_class_get_name: fn(Ptr) -> *const c_char;
    il2cpp_class_get_method_from_name: fn(Ptr, *const c_char, i32) -> Ptr;
    il2cpp_class_get_field_from_name: fn(Ptr, *const c_char) -> Ptr;
    il2cpp_field_get_offset: fn(Ptr) -> usize;
    il2cpp_field_get_flags: fn(Ptr) -> i32;
    il2cpp_method_get_name: fn(Ptr) -> *const c_char;
    il2cpp_method_get_param_count: fn(Ptr) -> u32;
    il2cpp_runtime_invoke: fn(Ptr, Ptr, *mut Ptr, *mut Ptr) -> Ptr;
    il2cpp_thread_attach: fn(Ptr) -> Ptr;
    il2cpp_string_new: fn(*const c_char) -> Ptr;
    il2cpp_resolve_icall: fn(*const c_char) -> *const c_void;
}

pub const FIELD_ATTRIBUTE_STATIC: i32 = 0x10;

pub struct Runtime {
    pub api: Api,
    pub domain: Ptr,
    pub images: HashMap<String, Ptr>,
    pub base: usize,
    pub size: usize,
    /// Offset of `methodPointer` inside MethodInfo (verified at runtime).
    pub method_ptr_offset: usize,
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap_or_default()
}

unsafe fn to_string(p: *const c_char) -> String {
    read_cstr(p as usize, 512).unwrap_or_default()
}

impl Runtime {
    pub unsafe fn new(module: HMODULE) -> Result<Runtime, String> {
        let api = Api::load(module).map_err(|m| format!("missing il2cpp exports: {m:?}"))?;
        let domain = (api.il2cpp_domain_get)();
        if domain.is_null() {
            return Err("il2cpp_domain_get returned null".into());
        }
        let mut n = 0usize;
        let list = (api.il2cpp_domain_get_assemblies)(domain, &mut n);
        let mut images = HashMap::new();
        if !list.is_null() {
            for i in 0..n {
                let asm = *list.add(i);
                if asm.is_null() {
                    continue;
                }
                let img = (api.il2cpp_assembly_get_image)(asm);
                if img.is_null() {
                    continue;
                }
                let name = to_string((api.il2cpp_image_get_name)(img));
                images.insert(name, img);
            }
        }
        let (_, size) = pe_ident(module as usize).unwrap_or((0, 0));
        Ok(Runtime { api, domain, images, base: module as usize, size: size as usize, method_ptr_offset: 0 })
    }

    pub fn image(&self, name: &str) -> Option<Ptr> {
        self.images.get(name).copied()
    }

    pub unsafe fn class(&self, image: &str, ns: &str, name: &str) -> Option<Ptr> {
        let img = self.image(image)?;
        let k = (self.api.il2cpp_class_from_name)(img, cstr(ns).as_ptr(), cstr(name).as_ptr());
        (!k.is_null()).then_some(k)
    }

    pub unsafe fn method(&self, class: Ptr, name: &str, argc: i32) -> Option<Ptr> {
        let m = (self.api.il2cpp_class_get_method_from_name)(class, cstr(name).as_ptr(), argc);
        (!m.is_null()).then_some(m)
    }

    pub unsafe fn field(&self, class: Ptr, name: &str) -> Option<Ptr> {
        let f = (self.api.il2cpp_class_get_field_from_name)(class, cstr(name).as_ptr());
        (!f.is_null()).then_some(f)
    }

    pub unsafe fn method_name(&self, m: Ptr) -> String {
        to_string((self.api.il2cpp_method_get_name)(m))
    }

    /// Reads `MethodInfo::methodPointer` at the verified offset (fault-safe read).
    pub fn method_pointer(&self, m: Ptr) -> Option<usize> {
        read_usize(m as usize + self.method_ptr_offset).filter(|p| *p != 0)
    }

    pub fn in_module(&self, addr: usize) -> bool {
        addr >= self.base && addr < self.base + self.size
    }

    pub unsafe fn icall(&self, name: &str) -> Option<*const c_void> {
        let p = (self.api.il2cpp_resolve_icall)(cstr(name).as_ptr());
        (!p.is_null()).then_some(p)
    }
}
