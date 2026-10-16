//! 规则化变异原语（serde_json::Value 层，全部返回新值、不改底本）。
//!
//! 七规则与 06 §4.3 一一对应：字段改名／删必填／枚举换值／grounded 翻转／
//! ts 乱序／加未知字段／span 越界。原语不判断适用性——由 suites 按契约事实挑选位点。

use serde_json::{json, Map, Value};

/// 对象顶层键重命名（键不存在返回 None）。
pub fn rename_key(obj: &Value, key: &str, new_key: &str) -> Option<Value> {
    let mut map = obj.as_object()?.clone();
    let value = map.remove(key)?;
    map.insert(new_key.to_string(), value);
    Some(Value::Object(map))
}

/// 对象顶层删键（键不存在返回 None）。
pub fn drop_key(obj: &Value, key: &str) -> Option<Value> {
    let mut map = obj.as_object()?.clone();
    map.remove(key)?;
    Some(Value::Object(map))
}

/// 对象顶层插入未知键（非对象返回 None）。
pub fn add_unknown(obj: &Value) -> Option<Value> {
    let mut map = obj.as_object()?.clone();
    map.insert("mutated_unknown_field".to_string(), json!(true));
    Some(Value::Object(map))
}

/// 顶层键改值（键不存在返回 None）。
pub fn set_key(obj: &Value, key: &str, value: Value) -> Option<Value> {
    let mut map = obj.as_object()?.clone();
    if !map.contains_key(key) {
        return None;
    }
    map.insert(key.to_string(), value);
    Some(Value::Object(map))
}

/// 嵌套对象字段就地改（字段非对象返回 None）；返回改后的外层对象。
pub fn map_nested<F>(obj: &Value, field: &str, f: F) -> Option<Value>
where
    F: FnOnce(&mut Map<String, Value>),
{
    let mut map = obj.as_object()?.clone();
    let mut inner = map.get(field)?.as_object()?.clone();
    f(&mut inner);
    map.insert(field.to_string(), Value::Object(inner));
    Some(Value::Object(map))
}

/// 将 `script["ops"][index]` 替换为变异后的 op。
pub fn replace_op(script: &Value, index: usize, op: Value) -> Value {
    let mut mutated = script.clone();
    mutated["ops"][index] = op;
    mutated
}

/// 交换 `script["ops"]` 相邻两元素。
pub fn swap_adjacent_ops(script: &Value, index: usize) -> Option<Value> {
    let ops = script["ops"].as_array()?;
    let mut mutated_ops = ops.clone();
    let right = mutated_ops.get(index + 1)?.clone();
    mutated_ops[index + 1] = mutated_ops[index].clone();
    mutated_ops[index] = right;
    let mut mutated = script.clone();
    mutated["ops"] = Value::Array(mutated_ops);
    Some(mutated)
}
