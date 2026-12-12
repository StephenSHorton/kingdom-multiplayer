//! `mounted_gun` ability kind (ECOSYSTEM mod 4), single player.

use crate::content::{fail, field_ptr, get_obj, obj_name};
use crate::coop::{field_addr, invoke_inst, ACS};
use crate::il2cpp::{Ptr, Runtime};
use crate::json::Json;

const CORE: &str = "UnityEngine.CoreModule.dll";

unsafe fn get<T: Copy>(rt: &Runtime, obj: Ptr, m: &str) -> Option<T> {
    rt.unbox::<T>(invoke_inst(rt, obj, m, &mut []).ok()?)
}

unsafe fn fld<T: Copy>(rt: &Runtime, obj: Ptr, name: &str) -> Option<T> {
    field_addr(rt, obj, name).map(|a| *(a as *const T))
}

/// Every loaded object of a class (`Resources.FindObjectsOfTypeAll`), assets included.
pub(crate) unsafe fn all_of(rt: &Runtime, class: Ptr, max: usize) -> Vec<Ptr> {
    let Some(t) = rt.type_object(class) else { return vec![] };
    let Some(rk) = crate::nplayer::unity_class(rt, "Resources") else { return vec![] };
    let Some(m) = rt.methods_named(rk, "FindObjectsOfTypeAll", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m)) else { return vec![] };
    let Ok(arr) = rt.invoke(m, std::ptr::null_mut(), &mut [t]) else { return vec![] };
    crate::rules::array_items(rt, arr, max)
}

unsafe fn component_names(rt: &Runtime, go: Ptr) -> Vec<Json> {
    let Some(ck) = crate::nplayer::unity_class(rt, "Component") else { return vec![] };
    let Some(t) = rt.type_object(ck) else { return vec![] };
    let Some(gk) = crate::nplayer::unity_class(rt, "GameObject") else { return vec![] };
    let Some(m) = rt.methods_named(gk, "GetComponents", 1).into_iter().find(|m| !(rt.api.il2cpp_method_is_generic)(*m) && rt.param_type_name(*m, 0) == "System.Type") else { return vec![] };
    let Ok(arr) = rt.invoke(m, go, &mut [t]) else { return vec![] };
    crate::rules::array_items(rt, arr, 40).into_iter().map(|c| Json::from(rt.class_name_of(c))).collect()
}

unsafe fn sprite_json(rt: &Runtime, sp: Ptr) -> Json {
    Json::obj()
        .with("name", obj_name(rt, sp))
        .with("rect", get::<[f32; 4]>(rt, sp, "get_rect").map(|r| r.iter().map(|v| Json::from(*v as f64)).collect::<Vec<_>>()))
        .with("pivot_px", get::<[f32; 2]>(rt, sp, "get_pivot").map(|r| r.iter().map(|v| Json::from(*v as f64)).collect::<Vec<_>>()))
        .with("ppu", get::<f32>(rt, sp, "get_pixelsPerUnit").map(|v| v as f64))
}

unsafe fn arrow_prefab_json(rt: &Runtime, arrow: Ptr) -> Json {
    let go = get_obj(rt, arrow, "get_gameObject");
    let mut j = Json::obj().with("go", go.and_then(|g| obj_name(rt, g)));
    if let Some(g) = go {
        j.set("components", component_names(rt, g));
        if let Ok(sr) = crate::nplayer::component(rt, g, CORE, "UnityEngine", "SpriteRenderer", true) {
            j.set("sprite", get_obj(rt, sr, "get_sprite").map(|s| sprite_json(rt, s)));
            j.set("material", get_obj(rt, sr, "get_sharedMaterial").and_then(|m| obj_name(rt, m)));
        }
        if let Ok(rb) = crate::nplayer::component(rt, g, "UnityEngine.Physics2DModule.dll", "UnityEngine", "Rigidbody2D", false) {
            j.set("gravity_scale", get::<f32>(rt, rb, "get_gravityScale").map(|v| v as f64));
        }
        let pool = rt.class(ACS, "", "Pool").and_then(|k| rt.method(k, "GetPoolFromPrefabAsset", 1)).and_then(|m| rt.invoke(m, std::ptr::null_mut(), &mut [g]).ok()).filter(|p| !p.is_null());
        if let Some(p) = pool {
            j.set("pool", Json::obj().with("name", get_obj(rt, p, "get_gameObject").and_then(|g| obj_name(rt, g))).with("sync", fld::<u8>(rt, p, "sync").map(|v| v != 0)).with("sync_id", fld::<i16>(rt, p, "syncID").map(|v| v as i64)).with("capacity", fld::<i32>(rt, p, "capacity").map(|v| v as i64)).with("expendable", fld::<u8>(rt, p, "expendable").map(|v| v != 0)));
        }
        if let Ok(per) = crate::nplayer::component(rt, g, ACS, "", "Persistent", false) {
            j.set("persistent_path", field_ptr(rt, per, "path").and_then(|s| rt.read_string(s)));
        }
    }
    j.set("hit_damage", fld::<i32>(rt, arrow, "hitDamage").map(|v| v as i64));
    j.set("can_bounce", fld::<u8>(rt, arrow, "canBounce").map(|v| v != 0));
    j.set("should_orientate", fld::<u8>(rt, arrow, "shouldOrientate").map(|v| v != 0));
    j.set("fire_arrow", fld::<u8>(rt, arrow, "isFireArrow").map(|v| v != 0));
    j.set("always_trail", fld::<u8>(rt, arrow, "_alwaysDrawTrail").map(|v| v != 0));
    j.set("damage_source", fld::<i32>(rt, arrow, "_damageSource").map(|v| v as i64));
    j
}

/// Read-only: the game's `ArrowAttack` assets with their arrow prefabs (components, sprite, pool,
/// `Persistent`), and the local monarch's action state.
pub fn cmd_gun_probe(_: &Json) -> Json {
    let Some(s) = crate::shared() else { return fail("failed", "runtime not up") };
    let rt = &s.rt;
    unsafe {
        let Some(ak) = rt.class(ACS, "", "ArrowAttack") else { return fail("failed", "ArrowAttack class") };
        let mut attacks = Vec::new();
        let mut prefabs: Vec<Ptr> = Vec::new();
        for a in all_of(rt, ak, 64) {
            let arrow = fld::<Ptr>(rt, a, "_arrowPrefab").filter(|p| !p.is_null());
            if let Some(p) = arrow {
                if !prefabs.contains(&p) {
                    prefabs.push(p);
                }
            }
            attacks.push(
                Json::obj()
                    .with("name", obj_name(rt, a))
                    .with("arrow", arrow.and_then(|p| get_obj(rt, p, "get_gameObject")).and_then(|g| obj_name(rt, g)))
                    .with("shot_magnitude", fld::<f32>(rt, a, "_shotMagnitude").map(|v| v as f64))
                    .with("max_lead", fld::<f32>(rt, a, "_maxLead").map(|v| v as f64))
                    .with("max_force_error", fld::<f32>(rt, a, "_maxForceError").map(|v| v as f64))
                    .with("drop_in_water", fld::<f32>(rt, a, "_dropInWaterProbability").map(|v| v as f64))
                    .with("origin_offset", fld::<[f32; 2]>(rt, a, "_arrowOriginOffset").map(|v| vec![Json::from(v[0] as f64), Json::from(v[1] as f64)]))
                    .with("gravity", fld::<f32>(rt, a, "_arrowGravity").map(|v| v as f64))
                    .with("length", fld::<f32>(rt, a, "_arrowLength").map(|v| v as f64))
                    .with("range", get::<f32>(rt, a, "get_Range").map(|v| v as f64)),
            );
        }
        let arrows: Vec<Json> = prefabs.iter().map(|p| arrow_prefab_json(rt, *p)).collect();
        let mut j = Json::obj().with("attacks", attacks).with("arrows", arrows);
        if let Some(p) = crate::coop::player(rt, crate::coop::is_client(rt)) {
            j.set("action_state", get::<i32>(rt, p, "get_actionState").map(|v| v as i64));
            if let Some(st) = field_ptr(rt, p, "_steed") {
                let abil: Vec<Json> = crate::nplayer::components_in_children(rt, get_obj(rt, st, "get_gameObject").unwrap_or(st), "SteedAbility")
                    .into_iter()
                    .map(|a| Json::obj().with("class", rt.class_name_of(a)).with("cooldown", fld::<f32>(rt, a, "_cooldown").map(|v| v as f64)).with("stamina_cost", fld::<f32>(rt, a, "_staminaCost").map(|v| v as f64)).with("duration", fld::<f32>(rt, a, "_duration").map(|v| v as f64)).with("ready", get::<u8>(rt, a, "get_IsAbilityReady").map(|v| v != 0)))
                    .collect();
                j.set("abilities", abil);
            }
        }
        j
    }
}
