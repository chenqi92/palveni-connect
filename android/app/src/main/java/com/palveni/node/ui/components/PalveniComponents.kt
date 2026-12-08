package com.palveni.node.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.palveni.node.ui.i18n.AppStrings
import com.palveni.node.ui.theme.LocalPalveniPalette

@Composable
fun PalveniCard(
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit
) {
    val palette = LocalPalveniPalette.current
    val shape = RoundedCornerShape(18.dp)
    val clickMod = if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier
    Surface(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .then(clickMod),
        shape = shape,
        color = palette.panel,
        border = BorderStroke(1.dp, palette.border)
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            content = content
        )
    }
}

@Composable
fun BrandMark(size: Dp = 32.dp) {
    val palette = LocalPalveniPalette.current
    Canvas(modifier = Modifier.size(size)) {
        val w = this.size.width
        val h = this.size.height
        val s = w / 32f
        drawRoundRect(
            color = Color(0xFF16161C),
            cornerRadius = CornerRadius(8f * s, 8f * s)
        )
        val gradient = Brush.linearGradient(
            colors = listOf(palette.amber, palette.accent, palette.peri),
            start = Offset.Zero,
            end = Offset(w, h)
        )
        val tri = Path().apply {
            moveTo(9f * s, 21.5f * s)
            lineTo(16f * s, 9.5f * s)
            lineTo(23f * s, 21.5f * s)
        }
        drawPath(
            path = tri,
            brush = gradient,
            style = Stroke(width = 2.4f * s, cap = StrokeCap.Round, join = StrokeJoin.Round)
        )
        drawLine(
            brush = gradient,
            start = Offset(9f * s, 21.5f * s),
            end = Offset(23f * s, 21.5f * s),
            strokeWidth = 2.4f * s,
            cap = StrokeCap.Round,
            pathEffect = PathEffect.dashPathEffect(floatArrayOf(2.2f * s, 3.2f * s))
        )
        drawCircle(color = palette.amber, radius = 3f * s, center = Offset(16f * s, 9.5f * s))
        drawCircle(color = palette.accent, radius = 3f * s, center = Offset(9f * s, 21.5f * s))
        drawCircle(color = palette.peri, radius = 3f * s, center = Offset(23f * s, 21.5f * s))
    }
}

@Composable
fun StatusPill(
    label: String,
    color: Color,
    modifier: Modifier = Modifier
) {
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(999.dp))
            .background(color.copy(alpha = 0.14f))
            .border(1.dp, color.copy(alpha = 0.35f), RoundedCornerShape(999.dp))
            .padding(horizontal = 10.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Box(
            modifier = Modifier
                .size(7.dp)
                .clip(CircleShape)
                .background(color)
        )
        Spacer(modifier = Modifier.width(6.dp))
        Text(
            text = label,
            color = color,
            fontSize = 12.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1
        )
    }
}

@Composable
fun SectionHeader(title: String, modifier: Modifier = Modifier) {
    val palette = LocalPalveniPalette.current
    Text(
        text = title,
        color = palette.muted,
        fontSize = 12.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = 0.4.sp,
        modifier = modifier.padding(bottom = 10.dp)
    )
}

@Composable
fun KeyValueRow(
    label: String,
    value: String,
    mono: Boolean = false,
    valueColor: Color? = null,
    onClick: (() -> Unit)? = null
) {
    val palette = LocalPalveniPalette.current
    val rowMod = if (onClick != null) {
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .clickable(onClick = onClick)
            .padding(vertical = 6.dp)
    } else {
        Modifier
            .fillMaxWidth()
            .padding(vertical = 6.dp)
    }
    Row(
        modifier = rowMod,
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = label,
            color = palette.muted,
            fontSize = 13.sp,
            modifier = Modifier.padding(end = 12.dp)
        )
        Text(
            text = value,
            color = valueColor ?: palette.text,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
            fontFamily = if (mono) FontFamily.Monospace else FontFamily.Default,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
fun <T> SegmentedRow(
    options: List<Pair<T, String>>,
    selected: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier
) {
    val palette = LocalPalveniPalette.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(palette.panelRaised)
            .border(1.dp, palette.border, RoundedCornerShape(12.dp))
            .padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        for ((item, label) in options) {
            val active = item == selected
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(36.dp)
                    .clip(RoundedCornerShape(9.dp))
                    .background(if (active) palette.accent.copy(alpha = 0.2f) else Color.Transparent)
                    .border(
                        width = if (active) 1.dp else 0.dp,
                        color = if (active) palette.accent.copy(alpha = 0.55f) else Color.Transparent,
                        shape = RoundedCornerShape(9.dp)
                    )
                    .clickable { onSelect(item) },
                contentAlignment = Alignment.Center
            ) {
                Text(
                    text = label,
                    color = if (active) palette.text else palette.muted,
                    fontSize = 12.5.sp,
                    fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(horizontal = 6.dp)
                )
            }
        }
    }
}

fun formatAgo(nowSecs: ULong, thenSecs: ULong?, strings: AppStrings): String {
    if (thenSecs == null || thenSecs == 0uL) return strings.notMeasured
    val diff = if (nowSecs >= thenSecs) (nowSecs - thenSecs).toLong() else 0L
    return when {
        diff < 60 -> strings.justNow
        diff < 3600 -> strings.minAgo(diff / 60)
        diff < 86400 -> strings.hAgo(diff / 3600)
        else -> strings.dAgo(diff / 86400)
    }
}

fun formatRemaining(nowSecs: ULong, targetSecs: ULong, isZh: Boolean): String {
    val secs = if (targetSecs > nowSecs) (targetSecs - nowSecs).toLong() else 0L
    return when {
        secs < 60 -> if (isZh) "${secs} 秒" else "${secs}s"
        secs < 3600 -> {
            val m = secs / 60
            val s = secs % 60
            if (isZh) "${m} 分 ${s} 秒" else "${m}m ${s}s"
        }
        else -> {
            val h = secs / 3600
            val m = (secs % 3600) / 60
            if (isZh) "${h} 小时 ${m} 分" else "${h}h ${m}m"
        }
    }
}
