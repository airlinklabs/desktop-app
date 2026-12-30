package dev.airlink.client.mixin;

import dev.airlink.client.AirlinkClient;
import dev.airlink.client.screen.AirlinkServersScreen;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.multiplayer.JoinMultiplayerScreen;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(JoinMultiplayerScreen.class)
public abstract class JoinMultiplayerScreenMixin extends Screen {
	private JoinMultiplayerScreenMixin(Component title) {
		super(title);
	}

	@Inject(method = "init", at = @At("HEAD"))
	private void airlink$addServers(CallbackInfo ci) {
		JoinMultiplayerScreen self = (JoinMultiplayerScreen) (Object) this;
		AirlinkClient.inject(((JoinMultiplayerScreenAccessor) self).airlink$getServers());
	}

	@Inject(method = "init", at = @At("TAIL"))
	private void airlink$addButton(CallbackInfo ci) {
		if (this.minecraft == null) return;
		this.addRenderableWidget(Button.builder(Component.literal("Airlink"), b -> this.minecraft.setScreen(new AirlinkServersScreen(this)))
			.bounds(8, 8, 78, 20)
			.build());
	}

	@Inject(method = "removed", at = @At("HEAD"))
	private void airlink$removeServers(CallbackInfo ci) {
		JoinMultiplayerScreen self = (JoinMultiplayerScreen) (Object) this;
		AirlinkClient.remove(((JoinMultiplayerScreenAccessor) self).airlink$getServers());
	}
}
