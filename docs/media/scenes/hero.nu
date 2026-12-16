# Landing page: the showcase notebook. SymPy finds the Lorenz system's fixed
# points, then 120 pre-rendered frames of the attractor and a Mandelbrot dive
# play inline at 30 a second. Paced for a first-time viewer. The setup cell
# (imports, integration, rendering the frames) runs off camera: half a minute
# of a progress bar, which has its own clip.
# Record it on a GPU (record.nu's default where there is one): in software
# kitty paints about 12 of the animation's 30 frames a second.
# the Mandelbrot palette stays, and the fixed-point matrix renders at its natural size
# image_scale 1: the frames are rendered at the terminal's width (chaos.py) and
# shown pixel for pixel, instead of enlarged by a percent to fill it
config {recolor_plots: false, image_scale: 1, max_image_rows: 16, max_math_rows: 6}
send "jotter chaos.ipynb" --delay 0ms
key enter
wait-for "○ idle"
key r # setup
# its progress bar's last step: the cell is taller than the screen by then,
# and its "In [1]" has scrolled off
wait-for "120/120" --timeout 180sec
key z t # the equations at the top: the setup cell stays off camera
rec start
pause 1000ms
key r # the markdown cell: the equations
pause 700ms
key r # the fixed points
settle
pause 1800ms # read them
key r # play
settle
pause 1500ms
rec stop
