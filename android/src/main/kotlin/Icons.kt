package io.github.unayung.omaportal

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

/** Drawn for this app, as lines in a square of 24. */
object Icons {
    val back = lines("M15 5L8 12L15 19")
    val add = lines("M12 5V19M5 12H19")
    val close = lines("M7 7L17 17M17 7L7 17")
    val more = lines("M12 5.5H12.01M12 12H12.01M12 18.5H12.01", 2.8f)
    val find = lines("M10.5 4A6.5 6.5 0 1 1 10.5 17A6.5 6.5 0 1 1 10.5 4ZM15.3 15.3L20 20")
    val copy = lines("M9.5 8.5H19A1.5 1.5 0 0 1 20.5 10V19A1.5 1.5 0 0 1 19 20.5H9.5A1.5 1.5 0 0 1 8 19V10A1.5 1.5 0 0 1 9.5 8.5ZM16 5A1.5 1.5 0 0 0 14.5 3.5H5A1.5 1.5 0 0 0 3.5 5V14A1.5 1.5 0 0 0 5 15.5")
    val share = lines("M12 15V3.5M7.5 8L12 3.5L16.5 8M5 12V19A1.5 1.5 0 0 0 6.5 20.5H17.5A1.5 1.5 0 0 0 19 19V12")
    val computer = lines("M4.5 4.5H19.5A1.5 1.5 0 0 1 21 6V15A1.5 1.5 0 0 1 19.5 16.5H4.5A1.5 1.5 0 0 1 3 15V6A1.5 1.5 0 0 1 4.5 4.5ZM12 16.5V20M8 20H16")
    val window = lines("M5 5H19A2 2 0 0 1 21 7V17A2 2 0 0 1 19 19H5A2 2 0 0 1 3 17V7A2 2 0 0 1 5 5ZM3 9.5H21")
    val keyboard = lines("M4 6H20A2 2 0 0 1 22 8V16A2 2 0 0 1 20 18H4A2 2 0 0 1 2 16V8A2 2 0 0 1 4 6ZM6 10H6.01M10 10H10.01M14 10H14.01M18 10H18.01M8 14H16")
    val sound = lines("M4 9.5V14.5H7.5L12 18.5V5.5L7.5 9.5ZM15.5 9A4.2 4.2 0 0 1 15.5 15M18 6.5A7.8 7.8 0 0 1 18 17.5")
    val silence = lines("M4 9.5V14.5H7.5L12 18.5V5.5L7.5 9.5ZM16 9.5L21 14.5M21 9.5L16 14.5")
    val controller = lines("M7.5 7H16.5A5 5 0 0 1 21.4 11L22 15.2A2.6 2.6 0 0 1 17.6 17.3L15.5 15H8.5L6.4 17.3A2.6 2.6 0 0 1 2 15.2L2.6 11A5 5 0 0 1 7.5 7ZM8 9.5V12.5M6.5 11H9.5M15 12H15.01M17 10H17.01")
    val larger = lines("M14 4H20V10M20 4L13.5 10.5M10 20H4V14M4 20L10.5 13.5")
    val smaller = lines("M20 10H14V4M14 10L20.5 3.5M4 14H10V20M10 14L3.5 20.5")

    private fun lines(path: String, width: Float = 1.7f) = ImageVector.Builder(defaultWidth = 24.dp, defaultHeight = 24.dp, viewportWidth = 24f, viewportHeight = 24f)
        .addPath(
            addPathNodes(path), stroke = SolidColor(Color.White), strokeLineWidth = width,
            strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round,
        ).build()
}
