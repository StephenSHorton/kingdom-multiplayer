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
    il2cpp_string_new_utf16: fn(*const u16, i32) -> Ptr;
    il2cpp_string_length: fn(Ptr) -> i32;
    il2cpp_string_chars: fn(Ptr) -> *const u16;
    il2cpp_object_unbox: fn(Ptr) -> Ptr;
    il2cpp_object_get_class: fn(Ptr) -> Ptr;
    il2cpp_field_get_value: fn(Ptr, Ptr, *mut c_void) -> ();
    il2cpp_field_static_get_value: fn(Ptr, *mut c_void) -> ();
    il2cpp_method_get_flags: fn(Ptr, *mut u32) -> u32;
    il2cpp_class_get_methods: fn(Ptr, *mut Ptr) -> Ptr;
    il2cpp_class_get_parent: fn(Ptr) -> Ptr;
    il2cpp_array_length: fn(Ptr) -> u32;
    // Unity 6 IL2CPP: Il2CppGCHandle is pointer-sized (was uint32_t in older runtimes).
    il2cpp_gchandle_new: fn(Ptr, bool) -> usize;
    il2cpp_gchandle_get_target: fn(usize) -> Ptr;
    il2cpp_gchandle_free: fn(usize) -> ();
    il2cpp_is_vm_thread: fn(Ptr) -> bool;
    il2cpp_thread_current: fn() -> Ptr;
    // M4 (nplayer.rs): reference field writes, nested coroutine classes, System.Type objects.
    il2cpp_gc_wbarrier_set_field: fn(Ptr, *mut Ptr, Ptr) -> ();
    il2cpp_class_get_nested_types: fn(Ptr, *mut Ptr) -> Ptr;
    il2cpp_class_get_type: fn(Ptr) -> Ptr;
    il2cpp_type_get_object: fn(Ptr) -> Ptr;
    il2cpp_method_is_generic: fn(Ptr) -> bool;
    // M5: re-log managed exceptions our scoped dispatch catches (il2cpp_runtime_invoke swallows them).
    il2cpp_format_exception: fn(Ptr, *mut c_char, i32) -> ();
    il2cpp_method_get_param: fn(Ptr, u32) -> Ptr;
    il2cpp_type_get_name: fn(Ptr) -> *const c_char;
    il2cpp_object_new: fn(Ptr) -> Ptr;
}

pub const FIELD_ATTRIBUTE_STATIC: i32 = 0x10;
pub const METHOD_ATTRIBUTE_STATIC: u32 = 0x10;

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

    /// All methods of `class` (own methods only, not inherited) with this name and arg count.
    pub unsafe fn methods_named(&self, class: Ptr, name: &str, argc: u32) -> Vec<Ptr> {
        let mut out = Vec::new();
        let mut iter: Ptr = std::ptr::null_mut();
        loop {
            let m = (self.api.il2cpp_class_get_methods)(class, &mut iter);
            if m.is_null() {
                break;
            }
            if (self.api.il2cpp_method_get_param_count)(m) == argc && self.method_name(m) == name {
                out.push(m);
            }
        }
        out
    }

    pub unsafe fn is_static(&self, m: Ptr) -> bool {
        let mut impl_flags = 0u32;
        (self.api.il2cpp_method_get_flags)(m, &mut impl_flags) & METHOD_ATTRIBUTE_STATIC != 0
    }

    /// `il2cpp_runtime_invoke` with the exception captured (never unwinds into Rust).
    /// Must run on an attached il2cpp thread (the Unity main thread in practice).
    pub unsafe fn invoke(&self, m: Ptr, obj: Ptr, args: &mut [*mut c_void]) -> Result<Ptr, String> {
        let mut exc: Ptr = std::ptr::null_mut();
        let argp = if args.is_empty() { std::ptr::null_mut() } else { args.as_mut_ptr() };
        let r = (self.api.il2cpp_runtime_invoke)(m, obj, argp, &mut exc);
        if !exc.is_null() {
            let k = (self.api.il2cpp_object_get_class)(exc);
            let name = if k.is_null() { "?".to_string() } else { to_string((self.api.il2cpp_class_get_name)(k)) };
            return Err(format!("managed exception {name} in {}", self.method_name(m)));
        }
        Ok(r)
    }

    /// A new instance of `class` with its parameterless constructor run.
    pub unsafe fn new_object(&self, class: Ptr) -> Result<Ptr, String> {
        let o = (self.api.il2cpp_object_new)(class);
        if o.is_null() {
            return Err("il2cpp_object_new returned null".into());
        }
        if let Some(ctor) = self.method(class, ".ctor", 0) {
            self.invoke(ctor, o, &mut [])?;
        }
        Ok(o)
    }

    /// Type name of parameter `i` of method `m` (e.g. "System.String").
    pub unsafe fn param_type_name(&self, m: Ptr, i: u32) -> String {
        let t = (self.api.il2cpp_method_get_param)(m, i);
        if t.is_null() {
            return String::new();
        }
        // The returned buffer is malloc'ed by il2cpp; a few bytes per call, test drivers only.
        to_string((self.api.il2cpp_type_get_name)(t))
    }

    /// Like `invoke`, but hands back the managed exception object (for re-logging) with its text.
    pub unsafe fn invoke_ex(&self, m: Ptr, obj: Ptr, args: &mut [*mut c_void]) -> Result<Ptr, (String, Ptr)> {
        let mut exc: Ptr = std::ptr::null_mut();
        let argp = if args.is_empty() { std::ptr::null_mut() } else { args.as_mut_ptr() };
        let r = (self.api.il2cpp_runtime_invoke)(m, obj, argp, &mut exc);
        if !exc.is_null() {
            return Err((format!("{} in {}", self.format_exception(exc), self.method_name(m)), exc));
        }
        Ok(r)
    }

    /// `il2cpp_format_exception`: "Type: message" (no stack trace).
    pub unsafe fn format_exception(&self, exc: Ptr) -> String {
        if exc.is_null() {
            return String::new();
        }
        let mut buf = [0 as c_char; 1024];
        (self.api.il2cpp_format_exception)(exc, buf.as_mut_ptr(), buf.len() as i32 - 1);
        buf[buf.len() - 1] = 0;
        let s = to_string(buf.as_ptr());
        if s.is_empty() {
            let k = (self.api.il2cpp_object_get_class)(exc);
            if k.is_null() {
                "managed exception".into()
            } else {
                to_string((self.api.il2cpp_class_get_name)(k))
            }
        } else {
            s
        }
    }

    /// Hands a managed exception to `UnityEngine.Debug.LogException(Exception)`, so it lands in
    /// Player.log with its stack trace as it would have without our scoped dispatch.
    pub unsafe fn log_exception(&self, exc: Ptr) -> bool {
        if exc.is_null() {
            return false;
        }
        let Some(k) = self.class("UnityEngine.CoreModule.dll", "UnityEngine", "Debug") else { return false };
        let Some(m) = self.methods_named(k, "LogException", 1).into_iter().next() else { return false };
        self.invoke(m, std::ptr::null_mut(), &mut [exc]).is_ok()
    }

    /// Finds `image/ns.class::method(argc)` and invokes it statically.
    pub unsafe fn call_static(&self, image: &str, ns: &str, class: &str, method: &str, args: &mut [*mut c_void]) -> Result<Ptr, String> {
        let k = self.class(image, ns, class).ok_or_else(|| format!("class {ns}.{class} not found"))?;
        let m = self.method(k, method, args.len() as i32).ok_or_else(|| format!("{class}.{method}/{} not found", args.len()))?;
        // An instance method invoked with a null `this` is a native access violation, not a
        // managed exception: refuse it.
        if !self.is_static(m) {
            return Err(format!("{class}.{method} is an instance method"));
        }
        self.invoke(m, std::ptr::null_mut(), args)
    }

    pub unsafe fn unbox<T: Copy>(&self, boxed: Ptr) -> Option<T> {
        if boxed.is_null() {
            return None;
        }
        let p = (self.api.il2cpp_object_unbox)(boxed) as *const T;
        (!p.is_null()).then(|| std::ptr::read_unaligned(p))
    }

    pub unsafe fn new_string(&self, s: &str) -> Ptr {
        let w: Vec<u16> = s.encode_utf16().collect();
        (self.api.il2cpp_string_new_utf16)(w.as_ptr(), w.len() as i32)
    }

    pub unsafe fn read_string(&self, s: Ptr) -> Option<String> {
        if s.is_null() {
            return None;
        }
        let n = (self.api.il2cpp_string_length)(s);
        let p = (self.api.il2cpp_string_chars)(s);
        if n < 0 || p.is_null() {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize)))
    }

    /// Reads an instance field (by name) of `obj` into a `T`.
    pub unsafe fn get_field<T: Copy + Default>(&self, obj: Ptr, name: &str) -> Option<T> {
        if obj.is_null() {
            return None;
        }
        let k = (self.api.il2cpp_object_get_class)(obj);
        let f = self.field(k, name)?;
        let mut v = T::default();
        (self.api.il2cpp_field_get_value)(obj, f, &mut v as *mut T as *mut c_void);
        Some(v)
    }

    pub unsafe fn get_static_field<T: Copy + Default>(&self, class: Ptr, name: &str) -> Option<T> {
        let f = self.field(class, name)?;
        let mut v = T::default();
        (self.api.il2cpp_field_static_get_value)(f, &mut v as *mut T as *mut c_void);
        Some(v)
    }

    pub unsafe fn class_name_of(&self, obj: Ptr) -> String {
        if obj.is_null() {
            return "null".into();
        }
        let k = (self.api.il2cpp_object_get_class)(obj);
        to_string((self.api.il2cpp_class_get_name)(k))
    }

    /// The method `name`/`argc` of the first nested class that starts with `prefix` and has it (a
    /// lambda's closure class: its number changes between builds).
    pub unsafe fn nested_class_with(&self, outer: Ptr, prefix: &str, name: &str, argc: i32) -> Option<Ptr> {
        let mut iter: Ptr = std::ptr::null_mut();
        loop {
            let k = (self.api.il2cpp_class_get_nested_types)(outer, &mut iter);
            if k.is_null() {
                return None;
            }
            if to_string((self.api.il2cpp_class_get_name)(k)).starts_with(prefix) {
                if let Some(m) = self.method(k, name, argc) {
                    return Some(m);
                }
            }
        }
    }

    /// A nested type of `outer` whose name starts with `prefix` (compiler-generated coroutine
    /// classes such as `<SendCatchup>d__98`: matched without the numeric suffix).
    pub unsafe fn nested_class(&self, outer: Ptr, prefix: &str) -> Option<Ptr> {
        let mut iter: Ptr = std::ptr::null_mut();
        loop {
            let k = (self.api.il2cpp_class_get_nested_types)(outer, &mut iter);
            if k.is_null() {
                return None;
            }
            if to_string((self.api.il2cpp_class_get_name)(k)).starts_with(prefix) {
                return Some(k);
            }
        }
    }

    /// The `System.Type` object of a class (for `GetComponent(Type)` and friends).
    pub unsafe fn type_object(&self, class: Ptr) -> Option<Ptr> {
        let t = (self.api.il2cpp_class_get_type)(class);
        if t.is_null() {
            return None;
        }
        let o = (self.api.il2cpp_type_get_object)(t);
        (!o.is_null()).then_some(o)
    }

    /// Stores a reference into an object's field through the GC write barrier.
    pub unsafe fn set_ref_field(&self, obj: Ptr, addr: usize, value: Ptr) {
        (self.api.il2cpp_gc_wbarrier_set_field)(obj, addr as *mut Ptr, value);
    }

    /// True if the calling thread is attached to the il2cpp runtime.
    pub unsafe fn thread_attached(&self) -> bool {
        !(self.api.il2cpp_thread_current)().is_null()
    }
}
