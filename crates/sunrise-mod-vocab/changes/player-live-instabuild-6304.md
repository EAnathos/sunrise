# Live player abilities for infinite materials and game master blocks (#6304)

`handle:PlayerRef::has_infinite_materials` reads the current `instabuild` ability,
including changes made with `PlayerRef::set_abilities`. It no longer infers infinite
materials from creative mode. `handle:PlayerRef::can_use_game_master_blocks` uses
that same ability and still requires game master permission (level 2 or higher).
Use `PlayerRef::is_creative` if the question is about game mode itself.
