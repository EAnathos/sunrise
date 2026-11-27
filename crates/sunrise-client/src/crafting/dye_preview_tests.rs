use super::*;
use serde_json::json;

fn items() -> Items {
    crate::test_resources::items_with_components(&[
        ("test:ruby", json!({"minecraft:dye": "red"})),
        ("test:cloth", json!({})),
    ])
}

#[test]
fn a_stacks_own_dye_beats_its_prototype_and_a_removal_clears_it() {
    let items = items();
    let read = |stack: &ItemStack| preview_dye(stack, items.get(&stack.item));
    let (red, blue) = (14, 11);
    assert_eq!(read(&ItemStack::new("test:ruby", 1)), Some(red));
    assert_eq!(read(&ItemStack::new("test:cloth", 1)), None);
    let mut patched = ItemStack::new("test:ruby", 1);
    patched
        .data_mut()
        .set_other("minecraft:dye", Some(Tag::String("blue".into())));
    assert_eq!(read(&patched), Some(blue));
    let mut removed = ItemStack::new("test:ruby", 1);
    removed
        .data_mut()
        .set_other("!minecraft:dye", Some(Tag::Compound(Default::default())));
    assert_eq!(read(&removed), None);
}

#[test]
fn the_dye_recipe_preview_colours_by_the_dye_component_not_the_item_name() {
    let recipe = Special::Dye {
        target: Ingredient::of(vec!["test:cloth".into()]),
        dye: Ingredient::of(vec!["test:ruby".into()]),
        result: Template::parse(&json!("minecraft:leather_boots")).unwrap(),
    };
    let displays = recipe.book_displays(&items());
    let dyed: Vec<_> = displays[0]
        .variants
        .iter()
        .map(|stack| stack.data().unwrap().dyed_color)
        .collect();
    assert_eq!(dyed, [Some(0xB02E26)]);
}

#[test]
fn the_dye_recipe_preview_follows_the_dye_ingredients_resolved_stacks_in_order() {
    let mut blue = ItemStack::new("test:ruby", 1);
    blue.data_mut()
        .set_other("minecraft:dye", Some(Tag::String("blue".into())));
    let mut dye = Ingredient::of(vec!["test:ruby".into()]);
    dye.shown = Some(vec![blue, ItemStack::new("test:ruby", 1)]);
    let recipe = Special::Dye {
        target: Ingredient::of(vec!["test:cloth".into()]),
        dye,
        result: Template::parse(&json!("minecraft:leather_boots")).unwrap(),
    };
    let displays = recipe.book_displays(&items());
    let dyed: Vec<_> = displays[0]
        .variants
        .iter()
        .map(|stack| stack.data().unwrap().dyed_color)
        .collect();
    assert_eq!(dyed, [Some(0x3C44AA), Some(0xB02E26)]);
    let Display::Shapeless(inputs) = &displays[0].display else {
        panic!("the dye recipe is shapeless");
    };
    assert_eq!(inputs[1].shown.as_ref().map(Vec::len), Some(2));
}

#[test]
fn only_a_stack_with_the_dye_component_is_shown_as_a_dye_and_dyes() {
    let recipe = Special::Dye {
        target: Ingredient::of(vec!["test:cloth".into()]),
        dye: Ingredient::of(vec!["test:ruby".into(), "test:cloth".into()]),
        result: Template::parse(&json!("minecraft:leather_boots")).unwrap(),
    };
    let displays = recipe.book_displays(&items());
    let dyed: Vec<_> = displays[0]
        .variants
        .iter()
        .map(|stack| stack.data().unwrap().dyed_color)
        .collect();
    assert_eq!(dyed, [Some(0xB02E26)]);
    let shown: Vec<_> = displays[0]
        .stacks
        .iter()
        .map(|(index, stacks)| (*index, stacks.iter().map(|s| s.item.to_string()).collect()))
        .collect::<Vec<(usize, Vec<String>)>>();
    assert_eq!(shown, [(1, vec!["test:ruby".to_owned()])]);
}
