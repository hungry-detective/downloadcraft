//! Download Craft's bridge to the Android side of the app.
//!
//! Everything the Rust app asks of Android (the clipboard, notifications,
//! opening a file, pickers, the browser...) goes through one Java method,
//! `com.downloadcraft.app.Platform.call(Context, String name, String[] args)`,
//! which answers with a String (or null). One signature keeps this side
//! small: raw JNI, no JNI crate.
//!
//! Callable from any thread: a thread that is not attached to the Java VM
//! is attached for the call and detached after it.

use jni_sys::*;
use std::ffi::{c_void, CString};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The Platform class as a global reference (looked up once through the
/// app's class loader: FindClass on a native thread sees only system classes).
static PLATFORM: AtomicUsize = AtomicUsize::new(0);

/// The Java VM and the application's context, when the app was started
/// without its window ([`begin`]).
static OWN: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(0), AtomicUsize::new(0));

/// Started without the window (a link shared from another app): from here on
/// calls go through `context` (the application's), which stays for good.
/// The other Android libraries get them too, until [`give_back`].
///
/// # Safety
/// `env` and `context` are the ones a JNI method was called with.
pub unsafe fn begin(env: *mut c_void, context: *mut c_void) -> bool {
    let env = env as *mut JNIEnv;
    let e = &**env;
    let mut vm: *mut JavaVM = null_mut();
    if (e.GetJavaVM.unwrap())(env, &mut vm) != JNI_OK {
        return false;
    }
    let global = (e.NewGlobalRef.unwrap())(env, context as jobject);
    OWN.1.store(global as usize, Ordering::Release);
    OWN.0.store(vm as usize, Ordering::Release);
    ndk_context::initialize_android_context(vm as *mut c_void, global as *mut c_void);
    true
}

/// The window's library is about to set those libraries' context itself, and
/// stops the app when somebody did already. Our own calls keep theirs.
///
/// # Safety
/// Once, after [`begin`].
pub unsafe fn give_back() {
    ndk_context::release_android_context();
}

/// `Platform.call(name, args)`; `None` when Android is not reachable, the
/// call threw, or it answered null.
pub fn call(name: &str, args: &[&str]) -> Option<String> {
    let (vm, context) = match OWN.0.load(Ordering::Acquire) {
        0 => {
            let ctx = ndk_context::android_context();
            (ctx.vm() as *mut JavaVM, ctx.context() as jobject)
        }
        vm => (vm as *mut JavaVM, OWN.1.load(Ordering::Acquire) as jobject),
    };
    if vm.is_null() || context.is_null() {
        return None;
    }
    unsafe {
        let ivm = &**vm;
        let mut env: *mut JNIEnv = null_mut();
        let mut attached = false;
        let got = (ivm.GetEnv?)(vm, &mut env as *mut *mut JNIEnv as *mut *mut c_void, JNI_VERSION_1_6);
        if got != JNI_OK {
            if (ivm.AttachCurrentThread?)(vm, &mut env as *mut *mut JNIEnv as *mut *mut c_void, null_mut()) != JNI_OK {
                return None;
            }
            attached = true;
        }
        let e = &**env;
        let out = if (e.PushLocalFrame?)(env, 64) == 0 {
            let r = call_in(env, context, name, args);
            (e.PopLocalFrame?)(env, null_mut());
            r
        } else {
            None
        };
        if attached {
            (ivm.DetachCurrentThread?)(vm);
        }
        out
    }
}

/// True when the last JNI call threw (the exception is printed and cleared).
unsafe fn threw(env: *mut JNIEnv) -> bool {
    let e = &**env;
    if (e.ExceptionCheck.unwrap())(env) != 0 {
        (e.ExceptionDescribe.unwrap())(env);
        (e.ExceptionClear.unwrap())(env);
        true
    } else {
        false
    }
}

unsafe fn jstring_of(env: *mut JNIEnv, s: &str) -> jstring {
    let e = &**env;
    let utf16: Vec<u16> = s.encode_utf16().collect();
    (e.NewString.unwrap())(env, utf16.as_ptr(), utf16.len() as jsize)
}

unsafe fn string_of(env: *mut JNIEnv, s: jstring) -> String {
    let e = &**env;
    let len = (e.GetStringLength.unwrap())(env, s) as usize;
    let chars = (e.GetStringChars.unwrap())(env, s, null_mut());
    if chars.is_null() {
        return String::new();
    }
    let out = String::from_utf16_lossy(std::slice::from_raw_parts(chars, len));
    (e.ReleaseStringChars.unwrap())(env, s, chars);
    out
}

unsafe fn platform_class(env: *mut JNIEnv, context: jobject) -> Option<jclass> {
    let cached = PLATFORM.load(Ordering::Acquire);
    if cached != 0 {
        return Some(cached as jclass);
    }
    let e = &**env;
    let cstr = |s: &str| CString::new(s).unwrap();
    let ctx_class = (e.GetObjectClass?)(env, context);
    let gcl = (e.GetMethodID?)(env, ctx_class, cstr("getClassLoader").as_ptr(), cstr("()Ljava/lang/ClassLoader;").as_ptr());
    if gcl.is_null() || threw(env) {
        return None;
    }
    let loader = (e.CallObjectMethodA?)(env, context, gcl, std::ptr::null());
    if loader.is_null() || threw(env) {
        return None;
    }
    let loader_class = (e.FindClass?)(env, cstr("java/lang/ClassLoader").as_ptr());
    let load = (e.GetMethodID?)(env, loader_class, cstr("loadClass").as_ptr(), cstr("(Ljava/lang/String;)Ljava/lang/Class;").as_ptr());
    if load.is_null() || threw(env) {
        return None;
    }
    let name = jstring_of(env, "com.downloadcraft.app.Platform");
    let arg = [jvalue { l: name }];
    let cls = (e.CallObjectMethodA?)(env, loader, load, arg.as_ptr());
    if cls.is_null() || threw(env) {
        return None;
    }
    let global = (e.NewGlobalRef?)(env, cls);
    PLATFORM.store(global as usize, Ordering::Release);
    Some(global as jclass)
}

unsafe fn call_in(env: *mut JNIEnv, context: jobject, name: &str, args: &[&str]) -> Option<String> {
    let e = &**env;
    let cls = platform_class(env, context)?;
    let cstr = |s: &str| CString::new(s).unwrap();
    let mid = (e.GetStaticMethodID?)(
        env,
        cls,
        cstr("call").as_ptr(),
        cstr("(Landroid/content/Context;Ljava/lang/String;[Ljava/lang/String;)Ljava/lang/String;").as_ptr(),
    );
    if mid.is_null() || threw(env) {
        return None;
    }
    let string_class = (e.FindClass?)(env, cstr("java/lang/String").as_ptr());
    let arr = (e.NewObjectArray?)(env, args.len() as jsize, string_class, null_mut());
    for (i, a) in args.iter().enumerate() {
        let s = jstring_of(env, a);
        (e.SetObjectArrayElement?)(env, arr, i as jsize, s);
        (e.DeleteLocalRef?)(env, s);
    }
    let jname = jstring_of(env, name);
    let params = [jvalue { l: context }, jvalue { l: jname }, jvalue { l: arr }];
    let res = (e.CallStaticObjectMethodA?)(env, cls, mid, params.as_ptr());
    if threw(env) || res.is_null() {
        return None;
    }
    Some(string_of(env, res))
}
