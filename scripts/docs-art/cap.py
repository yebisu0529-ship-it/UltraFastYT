import json
import sys

ARGS = json.loads(sys.argv[sys.argv.index('--') + 1])
source = open('C:/Users/owner/AppData/Local/Temp/ufyt-opus-work/blender/plate.py', encoding='utf-8').read()
source = source.replace("    legend = word(OUTLINES['key'][0], 0.004, 0.0, ink, ink)\n    place(legend, x=x, y=y)\n", '')
source = source.replace("    legend.location.z = base - drop + 0.53 * size * 0.7\n", '')
source = source.replace("cam_data = bpy.data.cameras.new('cam')", """for obj in [*made, plate]:
    bpy.data.objects.remove(obj)
scene.render.film_transparent = True
cam_data = bpy.data.cameras.new('cam')""")
source = source.replace("scene.render.image_settings.color_depth = '16'", "scene.render.image_settings.color_depth = '16'\nscene.render.image_settings.color_mode = 'RGBA'")
source = source.replace("key[0] - 1.2, key[1] - 1.2, key[0] + 1.2, key[1] + 1.2", "key[0] - 0.84, key[1] - 0.84, key[0] + 0.84, key[1] + 0.84")
exec(compile(source, 'plate.py', 'exec'))
