# Job: a machined manifold block

Design a small pneumatic manifold and motor mount in ryucad, to be ordered as a CNC-machined part from JLCCNC in 6061 aluminium. Finish it ready to order: export each part's STEP file into `{{DIR}}/out`, with a drawing of the block as PDF that calls out its threads.

- **Body:** one block, no larger than 90 x 60 x 40 mm.
- **Air:** one supply port on an end face feeds four outlet ports on the top face through internal passages. Ports are threaded M5, and passages are at least 2.5 mm across.
- **Motor:** a NEMA 17 motor bolts to one side face: four M3 screws on a 31 mm square, a 22 mm pilot 2 mm deep, and clearance for its 5 mm shaft right through the block. No passage may break into the shaft's hole.
- **Electronics pocket:** a rectangular pocket in the bottom face holds a 40 x 24 x 14 mm driver module that has square corners. The pocket is closed by a flush cover plate, 2 mm thick, held by four M2.5 screws. Model the cover plate too, as a second part.
- **Cable:** a slot leads a flat cable, 8 x 1 mm, from the pocket to an end face.
- **Mounting:** two M5 socket-head screws pass through the block from top to bottom with their heads sunk below the top.
- **Weight:** remove material where it isn't needed; the block will ride on a moving axis.
