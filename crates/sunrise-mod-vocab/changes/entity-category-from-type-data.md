# Entity categories come from type data

`EntityTypeKey::category` and `EntityRef::classification` read the registered type's category, including for the separately simulated ender dragon and its parts. Unknown category names in the prepared entity-type data are refused at load, as in vanilla's `MobCategory.CODEC`. There are no API signature, hook or Wire changes.
