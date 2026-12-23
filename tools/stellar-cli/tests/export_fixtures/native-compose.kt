package stellar.generated

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp

object StellarColors {
}

class StellarState {
}

@Composable
fun StellarView(
    state: StellarState = remember { StellarState() },
    onAction: (String) -> Unit = {},
) {
    Node00000000000a7000800000000000000a(state, onAction)
}

@Composable
private fun Node00000000000a7000800000000000000a(state: StellarState, onAction: (String) -> Unit) {
    Box(
        modifier = Modifier
            .width(500.dp)
            .height(300.dp),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .fillMaxHeight()
                .padding(start = 10.dp, top = 0.dp, end = 0.dp, bottom = 0.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.Start),
            verticalAlignment = Alignment.Top,
        ) {
            Node00000000000b7000800000000000000b(state, onAction)
            Node00000000000c7000800000000000000c(state, onAction)
            Node00000000000d7000800000000000000d(state, onAction)
        }
        Node00000000000e7000800000000000000e(state, onAction)
    }
}

@Composable
private fun RowScope.Node00000000000b7000800000000000000b(state: StellarState, onAction: (String) -> Unit) {
    Box(
        modifier = Modifier
            .width(100.dp)
            .height(50.dp),
    )
}

@Composable
private fun RowScope.Node00000000000c7000800000000000000c(state: StellarState, onAction: (String) -> Unit) {
    Box(
        modifier = Modifier
            .weight(1f)
            .offset(x = 3.dp, y = 4.dp)
            .height(40.dp),
    ) {
        Node00000000001070008000000000000010(state, onAction)
    }
}

@Composable
private fun BoxScope.Node00000000001070008000000000000010(state: StellarState, onAction: (String) -> Unit) {
    Box(
        modifier = Modifier
            .align(Alignment.TopStart)
            .width(30.dp)
            .height(10.dp),
    )
}

@Composable
private fun RowScope.Node00000000000d7000800000000000000d(state: StellarState, onAction: (String) -> Unit) {
    Box(
        modifier = Modifier
            .clearAndSetSemantics {}
            .width(20.dp)
            .height(20.dp),
    )
}

@Composable
private fun BoxScope.Node00000000000e7000800000000000000e(state: StellarState, onAction: (String) -> Unit) {
    Box(
        modifier = Modifier
            .align(Alignment.TopStart)
            .offset(x = 7.dp, y = 5.dp)
            .width(30.dp)
            .height(30.dp),
    )
}
