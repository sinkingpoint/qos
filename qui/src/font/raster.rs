pub fn raster(w: usize, h: usize, lines: Vec<(f64, f64, f64, f64)>) -> Vec<Vec<f64>> {
	let mut grid = vec![vec![0.; w + 1]; h];
	for (x1, y1, x2, y2) in lines {
		if y1 == y2 {
			continue;
		}

		let (top, bottom) = (y1.min(y2), y1.max(y2));

		let start_y = top.floor() as isize;
		let end_y = bottom.ceil() as isize;

		let gradient = (x2 - x1) / (y2 - y1);
		let set = (y2 - y1).signum();
		let start_y = start_y.max(0);
		let end_y = if end_y as usize > h { h as isize } else { end_y };
		for y in start_y..end_y {
			// The piece of the line inside this row. Rows in the middle of the line are fully covered, so
			// this is 1 for them, and less for the rows the line starts or ends in.
			let piece_top = top.max(y as f64);
			let piece_bottom = bottom.min(y as f64 + 1.);
			let coverage = piece_bottom - piece_top;

			// Where the line is halfway down its piece of the row.
			let x = x1 + ((piece_top + piece_bottom) / 2. - y1) * gradient;
			let pixel = x.floor();
			let frac = x - pixel;
			let pixel = pixel as usize;

			// Split the coverage of this between this pixel, and the next.
			grid[y as usize][pixel] += set * coverage * (1. - frac);
			grid[y as usize][pixel + 1] += set * coverage * frac;
		}
	}

	for row in grid.iter_mut() {
		let mut sum = 0.;
		for pixel in row.iter_mut().take(w) {
			sum += *pixel;
			// Overlapping contours can add up to more than 1, but a pixel can't be more than fully covered.
			*pixel = f64::min(sum.abs(), 1.);
		}

		// The extra column only held steps from edges on the far right, so it has no coverage of its own.
		row.truncate(w);
	}
	grid
}
