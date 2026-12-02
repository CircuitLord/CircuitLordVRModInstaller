using System;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Interactivity;
using Avalonia.Styling;

namespace BigWalkVRInstaller
{
    public partial class InstallAction : UserControl
    {
        public static readonly StyledProperty<InstallState> StateProperty = AvaloniaProperty.Register<InstallAction, InstallState>(nameof(State));
        public static readonly StyledProperty<string> LabelProperty = AvaloniaProperty.Register<InstallAction, string>(nameof(Label));
        public static readonly StyledProperty<bool> ShowChannelsProperty = AvaloniaProperty.Register<InstallAction, bool>(nameof(ShowChannels));
        public static readonly StyledProperty<bool> ActionEnabledProperty = AvaloniaProperty.Register<InstallAction, bool>(nameof(ActionEnabled), true);

        public static readonly RoutedEvent<RoutedEventArgs> ClickEvent =
            RoutedEvent.Register<InstallAction, RoutedEventArgs>(nameof(Click), RoutingStrategies.Bubble);
        public static readonly RoutedEvent<RoutedEventArgs> ChannelsClickEvent =
            RoutedEvent.Register<InstallAction, RoutedEventArgs>(nameof(ChannelsClick), RoutingStrategies.Bubble);

        public InstallState State { get => GetValue(StateProperty); set => SetValue(StateProperty, value); }
        public string Label { get => GetValue(LabelProperty); set => SetValue(LabelProperty, value); }
        public bool ShowChannels { get => GetValue(ShowChannelsProperty); set => SetValue(ShowChannelsProperty, value); }
        public bool ActionEnabled { get => GetValue(ActionEnabledProperty); set => SetValue(ActionEnabledProperty, value); }

        public event EventHandler<RoutedEventArgs> Click { add => AddHandler(ClickEvent, value); remove => RemoveHandler(ClickEvent, value); }
        public event EventHandler<RoutedEventArgs> ChannelsClick { add => AddHandler(ChannelsClickEvent, value); remove => RemoveHandler(ChannelsClickEvent, value); }

        public InstallAction()
        {
            InitializeComponent();
            Apply();
        }

        // every property declared here changes the action
        protected override void OnPropertyChanged(AvaloniaPropertyChangedEventArgs change)
        {
            base.OnPropertyChanged(change);
            if (change.Property.OwnerType == typeof(InstallAction)) Apply();
        }

        void Apply()
        {
            var installed = State == InstallState.Installed;
            // the joined edge squares off when the dropdown is shown
            var corners = ShowChannels ? new CornerRadius(6, 0, 0, 6) : new CornerRadius(6);
            ActionButton.Content = Label;
            ActionButton.IsEnabled = ActionEnabled;
            ActionButton.Theme = App.Resource<ControlTheme>(State == InstallState.Update ? "Update" : "Primary");
            ActionButton.IsVisible = !installed;
            InstalledChip.IsVisible = installed;
            ChannelsButton.Theme = App.Resource<ControlTheme>(State == InstallState.Install ? "ChannelsButton" : installed ? "ChannelsInstalled" : "ChannelsUpdate");
            ChannelsButton.IsVisible = ShowChannels;
            ActionButton.CornerRadius = corners;
            InstalledChip.CornerRadius = corners;
        }

        void Action_Click(object sender, RoutedEventArgs e) => RaiseEvent(new RoutedEventArgs(ClickEvent, this));
        void Channels_Click(object sender, RoutedEventArgs e) => RaiseEvent(new RoutedEventArgs(ChannelsClickEvent, this));
    }
}
